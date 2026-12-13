#include <libavfilter/version.h>
#include <libswresample/swresample.h>
#include <libswscale/swscale.h>
#include <stdio.h>
#include <math.h>
#include <libavutil/display.h>
#include <libavutil/hwcontext.h>
#include <stdlib.h>
#include <libplacebo/renderer.h>
#include <libplacebo/vulkan.h>

#include "video.h"
#include <libplacebo/shaders/custom.h>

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
    for (int i = 0; i < 2; ++i)
        for (int plane = 0; plane < 4; ++plane)
            pl_tex_destroy(gpu, &video->neighbors[i][plane]);
    pl_tex_destroy(gpu, &video->output);
    sws_freeContext(video->unpack);
    video->unpack = NULL;
}

void video_reset(struct player_video *video)
{
    pl_renderer_flush_cache(video->renderer);
    release_textures(video);
}

static void release_renderer(struct player_video *video)
{
    pl_renderer_destroy(&video->renderer);
    if (video->upscaler)
        pl_mpv_user_shader_destroy(&video->upscaler);
    release_textures(video);
}

// Imported devices belong to the window's Vulkan presenter.
void video_close(struct player_video *video)
{
    if (!video)
        return;
    if (video->vk) {
        pl_gpu_finish(video->vk->gpu);
        release_renderer(video);
        pl_vulkan_destroy(&video->vk);
    }
    pl_log_destroy(&video->log);
    free(video);
}

// Buffered playback and thumbnails use independent renderers and textures.
// Rust holds the headless device alive until the last renderer is released.
struct headless_device {
    pl_log log;
    pl_vulkan vk;
};

struct headless_device *video_device_open(bool *shareable, char *error)
{
    struct headless_device *device = calloc(1, sizeof(*device));
    if (!device) {
        snprintf(error, PLAYER_ERROR_SIZE, "Cannot allocate video device");
        return NULL;
    }
    device->log = pl_log_create(PL_API_VER, pl_log_params(
        .log_cb = pl_log_simple,
        .log_priv = stderr,
        .log_level = PL_LOG_WARN,
    ));
    device->vk = pl_vulkan_create(device->log, pl_vulkan_params(.allow_software = true));
    if (!device->vk) {
        snprintf(error, PLAYER_ERROR_SIZE, "libplacebo could not open a Vulkan device");
        pl_log_destroy(&device->log);
        free(device);
        return NULL;
    }
    *shareable = device->vk->gpu->limits.thread_safe;
    return device;
}

bool video_device_failed(const struct headless_device *device)
{
    return pl_gpu_is_failed(device->vk->gpu);
}

void video_device_close(struct headless_device *device)
{
    pl_gpu_finish(device->vk->gpu);
    pl_vulkan_destroy(&device->vk);
    pl_log_destroy(&device->log);
    free(device);
}

struct player_video *video_buffered_open(const struct headless_device *device)
{
    struct player_video *video = calloc(1, sizeof(*video));
    if (!video)
        return NULL;
    video->vk = device->vk;
    video->renderer = pl_renderer_create(device->log, video->vk->gpu);
    if (!video->renderer) {
        free(video);
        return NULL;
    }
    return video;
}

void video_buffered_close(struct player_video *video)
{
    release_renderer(video);
    free(video);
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
                                    const struct pl_frame *, const struct pl_frame *,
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

extern const uint8_t *plico_player_shader(const struct player_transform *, size_t *);

static void set_upscaler(struct player_video *video, const struct player_transform *transform,
                         struct pl_render_params *params)
{
    size_t len = 0;
    const uint8_t *source = plico_player_shader(transform, &len);
    if (!source)
        return;
    // Source addresses identify immutable embedded presets. Keep the last
    // parsed hook per Vulkan context, including across off/on comparisons.
    if (source != video->shader_source) {
        if (video->upscaler)
            pl_mpv_user_shader_destroy(&video->upscaler);
        video->shader_source = source;
        video->upscaler = pl_mpv_user_shader_parse(video->vk->gpu, (const char *)source, len);
        if (!video->upscaler)
            fprintf(stderr, "Anime4K shader unavailable, using default scaling\n");
    }
    if (video->upscaler) {
        params->hooks = &video->upscaler;
        params->num_hooks = 1;
    }
}

// Keep the current picture and temporal references in identical plane layouts.
// The caller releases the optional scratch frame after unmapping the texture.
static const AVFrame *prepare_frame(struct player_video *video, const AVFrame *frame,
                                    bool direct, AVFrame **scratch)
{
    if (direct)
        return frame;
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
    if (frame->format == AV_PIX_FMT_VIDEOTOOLBOX) {
        // FFmpeg locks the CVPixelBuffer for read access and propagates metadata.
        *scratch = av_frame_alloc();
        if (!*scratch || av_hwframe_map(*scratch, frame, AV_HWFRAME_MAP_READ) < 0) {
            av_frame_free(scratch);
            return NULL;
        }
    } else if (format != AV_PIX_FMT_NONE) {
        *scratch = unpack_frame(video, frame, format);
    } else {
        return frame;
    }
    return *scratch;
}

bool video_draw(struct player_video *video, pl_tex target, const struct player_frames *frames, bool direct,
                const struct player_transform *transform,
                const struct pl_color_adjustment *adjust)
{
    struct pl_render_params params = pl_render_default_params;
    AVFrame *converted = NULL;
    const AVFrame *frame = prepare_frame(video, frames->current, direct, &converted);
    if (!frame)
        return false;
    // Bob handles the clip boundaries and the first picture after a seek.
    // Progressive frames have PL_FIELD_NONE and bypass this stage.
    static const struct pl_deinterlace_params bob = { .algo = PL_DEINTERLACE_BOB };
    params.deinterlace_params = &bob;
    params.color_adjustment = adjust;
    set_upscaler(video, transform, &params);
    struct pl_frame refs[2];
    AVFrame *mapped[2] = { NULL, NULL };
    const AVFrame *neighbors[] = { frames->previous, frames->next };
    int count = 0;
    for (; count < 2 && neighbors[count]; ++count) {
        const AVFrame *ref = neighbors[count];
        if (ref->width != frames->current->width || ref->height != frames->current->height ||
            ref->format != frames->current->format ||
            pl_field_from_avframe(ref) != pl_field_from_avframe(frames->current))
            break;
        ref = prepare_frame(video, ref, direct, &mapped[count]);
        if (!ref)
            break;
        if (!pl_map_avframe_ex(video->vk->gpu, &refs[count], pl_avframe_params(
                .frame = ref, .tex = direct ? NULL : video->neighbors[count])))
            break;
    }
    static const struct pl_deinterlace_params adaptive = { .algo = PL_DEINTERLACE_BWDIF };
    if (count == 2)
        params.deinterlace_params = &adaptive;
    bool ok = plico_player_draw_frame(video->vk->gpu, video->renderer, target, frame,
                                      count == 2 ? &refs[0] : NULL, count == 2 ? &refs[1] : NULL,
                                      video->input, direct, transform, &params);
    for (int i = 0; i < count; ++i)
        pl_unmap_avframe(video->vk->gpu, &refs[i]);
    av_frame_free(&mapped[0]);
    av_frame_free(&mapped[1]);
    if (converted)
        av_frame_free(&converted);
    return ok;
}

// The first picture has no temporal neighbors. Compile the field variants
// against the same format after its real pixels have already been downloaded.
// No synthetic reference reaches the decoder history or presentation queue.
void video_warm_field(struct player_video *video, const AVFrame *frame,
                      const struct player_transform *transform,
                      const struct pl_color_adjustment *adjust)
{
    if (!frame || !frame->data[0] || !video->output)
        return;
    const struct player_frames frames = {frame, frame, frame};
    video_draw(video, video->output, &frames, false, transform, adjust);
}

int video_render(struct player_video *video, const struct player_frames *frames, unsigned char *rgba, uint32_t width, uint32_t height,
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

    if (!video_draw(video, video->output, frames, false, transform, adjust) || !pl_tex_download(gpu, pl_tex_transfer_params(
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
