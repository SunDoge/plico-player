#include <libavfilter/version.h>
#include <libswresample/swresample.h>
#include <libswscale/swscale.h>
#include <stdio.h>
#include <math.h>
#include <libavutil/display.h>
#include <stdlib.h>
#include <libplacebo/renderer.h>
#include <libplacebo/vulkan.h>

#include "video.h"

_Static_assert(PL_API_VER == PLAYER_PL_API_VER,
               "libplacebo ABI mismatch, run cargo xtask bindings");
// Emit the header-only FFmpeg mapping functions once for Rust.
#define PL_LIBAV_IMPLEMENTATION 1
#include <libplacebo/utils/libav.h>

_Static_assert(LIBAVCODEC_VERSION_MAJOR == PLAYER_CODEC &&
               LIBAVFORMAT_VERSION_MAJOR == PLAYER_FORMAT &&
               LIBAVUTIL_VERSION_MAJOR == PLAYER_UTIL &&
               LIBAVFILTER_VERSION_MAJOR == PLAYER_FILTER &&
               LIBSWRESAMPLE_VERSION_MAJOR == PLAYER_SWR,
               "FFmpeg ABI mismatch, regenerate bindings for the installed libraries");

static void release_textures(struct player_video *video)
{
    pl_gpu gpu = video->vk->gpu;
    for (int plane = 0; plane < 4; ++plane)
        pl_tex_destroy(gpu, &video->input[plane]);
    pl_tex_destroy(gpu, &video->output);
    sws_freeContext(video->unpack);
    video->unpack = NULL;
}

void video_reset(struct player_video *video)
{
    pl_renderer_flush_cache(video->renderer);
    release_textures(video);
}

void video_close(struct player_video *video)
{
    if (!video)
        return;
    if (video->vk) {
        pl_gpu gpu = video->vk->gpu;
        pl_gpu_finish(gpu);
        pl_renderer_destroy(&video->renderer);
        release_textures(video);
        pl_vulkan_destroy(&video->vk);
    }
    pl_log_destroy(&video->log);
    free(video);
}

struct player_video *video_open(char *error)
{
    struct player_video *video = calloc(1, sizeof(*video));
    if (!video) {
        snprintf(error, PLAYER_ERROR_SIZE, "Cannot allocate video renderer");
        return NULL;
    }
    video->log = pl_log_create(PL_API_VER, pl_log_params(
        .log_cb = pl_log_simple,
        .log_priv = stderr,
        .log_level = PL_LOG_WARN,
    ));
    video->vk = pl_vulkan_create(video->log, pl_vulkan_params(.allow_software = true));
    if (!video->vk) {
        snprintf(error, PLAYER_ERROR_SIZE, "libplacebo could not open a Vulkan device");
        goto fail;
    }
    video->renderer = pl_renderer_create(video->log, video->vk->gpu);
    if (!video->renderer) {
        snprintf(error, PLAYER_ERROR_SIZE, "Could not create the libplacebo video renderer");
        goto fail;
    }
    return video;

fail:
    video_close(video);
    return NULL;
}

// Individual frames may override container rotation. Prefer their matrix
// and report the same clockwise quarter-turn convention as libplacebo.
int video_orientation(const AVFrame *frame, const AVStream *stream)
{
    const AVFrameSideData *sd = av_frame_get_side_data(frame, AV_FRAME_DATA_DISPLAYMATRIX);
    const AVCodecParameters *par = stream->codecpar;
    const AVPacketSideData *fallback = av_packet_side_data_get(
        par->coded_side_data, par->nb_coded_side_data, AV_PKT_DATA_DISPLAYMATRIX);
    const uint8_t *matrix = NULL;
    if (sd && sd->size >= 9 * sizeof(int32_t))
        matrix = sd->data;
    else if (fallback && fallback->size >= 9 * sizeof(int32_t))
        matrix = fallback->data;
    if (!matrix)
        return 0;
    const double angle = av_display_rotation_get((const int32_t *)matrix);
    return isfinite(angle) ? pl_rotation_normalize(4.5 - angle / 90.0) : 0;
}

extern bool plico_player_draw_frame(pl_gpu, pl_renderer, pl_tex, const AVFrame *,
                                    pl_tex *, bool, const struct player_transform *,
                                    const struct pl_render_params *);

// Packed 4:2:2 shares chroma across adjacent pixels and indexed video
// needs a palette lookup. Neither has a plane layout libplacebo can upload.
static AVFrame *unpack_frame(struct player_video *video, const AVFrame *src,
                             enum AVPixelFormat format)
{
    const int w = src->width, h = src->height;
    video->unpack = sws_getCachedContext(video->unpack, w, h, src->format,
                                         w, h, format, SWS_POINT, NULL, NULL, NULL);
    if (!video->unpack)
        return NULL;

    AVFrame *dst = av_frame_alloc();
    if (!dst)
        return NULL;
    dst->width = w;
    dst->height = h;
    dst->format = format;
    if (av_frame_get_buffer(dst, 0) < 0 || av_frame_copy_props(dst, src) < 0 ||
        sws_scale(video->unpack, (const uint8_t *const *)src->data, src->linesize,
                  0, h, dst->data, dst->linesize) != h) {
        av_frame_free(&dst);
        return NULL;
    }
    return dst;
}

bool video_draw(struct player_video *video, pl_tex target, const AVFrame *frame, bool direct,
                const struct player_transform *transform,
                const struct pl_color_adjustment *adjust)
{
    struct pl_render_params params = pl_render_default_params;
    params.color_adjustment = adjust;
    enum AVPixelFormat format = AV_PIX_FMT_NONE;
    switch (frame->format) {
    case AV_PIX_FMT_YUYV422:
    case AV_PIX_FMT_UYVY422:
    case AV_PIX_FMT_YVYU422:
        format = AV_PIX_FMT_YUV422P;
        break;
    case AV_PIX_FMT_PAL8:
        format = AV_PIX_FMT_RGBA;
        break;
    }
    AVFrame *converted = NULL;
    if (!direct && format != AV_PIX_FMT_NONE) {
        converted = unpack_frame(video, frame, format);
        if (!converted)
            return false;
        frame = converted;
    }
    bool ok = plico_player_draw_frame(video->vk->gpu, video->renderer, target,
                                      frame, video->input, direct, transform, &params);
    if (converted)
        av_frame_free(&converted);
    return ok;
}

int video_render(struct player_video *video, const AVFrame *frame, unsigned char *rgba, uint32_t width, uint32_t height,
                const struct player_transform *transform,
                const struct pl_color_adjustment *adjust, char *error)
{
    pl_gpu gpu = video->vk->gpu;
    pl_fmt format = pl_find_named_fmt(gpu, "rgba8");
    if (!format || !pl_tex_recreate(gpu, &video->output, pl_tex_params(
        .w = width,
        .h = height,
        .format = format,
        .renderable = true,
        .host_readable = true,
        .blit_dst = true,
    )))
        goto fail;

    if (!video_draw(video, video->output, frame, false, transform, adjust) || !pl_tex_download(gpu, pl_tex_transfer_params(
        .tex = video->output,
        .ptr = rgba,
        .row_pitch = width * 4,
    )))
        goto fail;
    return 0;

fail:
    snprintf(error, PLAYER_ERROR_SIZE, "libplacebo could not render the decoded video frame");
    return -1;
}

// Keep version-specific renderer structures on the C side. Both copies live
// until pl_render_image returns. All other renderer settings are preserved.
bool video_render_hdr(pl_renderer renderer, const struct pl_frame *src,
                      const struct pl_frame *dst, const struct pl_render_params *base,
                      uint8_t curve)
{
    struct pl_render_params params = *base;
    struct pl_color_map_params map = params.color_map_params
        ? *params.color_map_params : pl_color_map_default_params;
    switch (curve) { // playback::ToneMap
    case 1: map.tone_mapping_function = &pl_tone_map_bt2390; break;
    case 2: map.tone_mapping_function = &pl_tone_map_reinhard; break;
    case 3: map.tone_mapping_function = &pl_tone_map_hable; break;
    default: return false;
    }
    params.color_map_params = &map;
    return pl_render_image(renderer, src, dst, &params);
}
