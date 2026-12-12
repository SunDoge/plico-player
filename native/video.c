#include "media.h"
#include <stdio.h>
#include <stdlib.h>
#include <libplacebo/renderer.h>
#include <libplacebo/vulkan.h>

#include "video.h"

_Static_assert(PL_API_VER == PLAYER_PL_API_VER,
               "libplacebo ABI mismatch, run cargo xtask bindings");
// Emit the header-only FFmpeg mapping functions once for Rust.
#define PL_LIBAV_IMPLEMENTATION 1
#include <libplacebo/utils/libav.h>

struct video_frame {
    int64_t pts;
    int64_t end;
    uint32_t width;
    uint32_t height;
    double aspect;
};

void video_close(struct player_video *video)
{
    if (!video)
        return;
    if (video->vk) {
        pl_gpu gpu = video->vk->gpu;
        pl_gpu_finish(gpu);
        pl_renderer_destroy(&video->renderer);
        for (int plane = 0; plane < 4; ++plane)
            pl_tex_destroy(gpu, &video->input[plane]);
        pl_tex_destroy(gpu, &video->output);
        pl_vulkan_destroy(&video->vk);
    }
    pl_log_destroy(&video->log);
    media_close(&video->stream);
    free(video);
}

struct player_video *video_open(const char *path, char *error)
{
    struct player_video *video = calloc(1, sizeof(*video));
    if (!video) {
        media_error(error, "Allocate video decoder", AVERROR(ENOMEM));
        return NULL;
    }
    int result = media_open(&video->stream, path, AVMEDIA_TYPE_VIDEO);
    if (result) {
        media_error(error, "Open video", result == 1 ? AVERROR_STREAM_NOT_FOUND : result);
        goto fail;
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

int64_t video_duration(const struct player_video *video)
{
    return video->stream.input->duration;
}

int video_seekable(const struct player_video *video)
{
    return video->stream.input->pb && (video->stream.input->pb->seekable & AVIO_SEEKABLE_NORMAL);
}

int video_seek(struct player_video *video, int64_t position, char *error)
{
    int result = media_seek(&video->stream, position);
    if (result < 0)
        media_error(error, "Seek video", result);
    return result;
}

int video_next(struct player_video *video, struct video_frame *frame, char *error)
{
    int result = media_next(&video->stream);
    if (result < 0) {
        media_error(error, "Decode video", result);
        return result;
    }
    if (result) {
        AVFrame *decoded = video->stream.frame;
        AVStream *track = video->stream.input->streams[video->stream.index];
        AVRational ratio = av_guess_sample_aspect_ratio(video->stream.input, track, decoded);
        frame->pts = media_pts(&video->stream);
        frame->end = video->stream.next_pts;
        frame->width = decoded->width;
        frame->height = decoded->height;
        frame->aspect = ratio.num > 0 && ratio.den > 0 ? av_q2d(ratio) : 1.;
    }
    return result;
}

extern bool plico_player_draw_frame(pl_gpu, pl_renderer, pl_tex, const AVFrame *, pl_tex *, bool);

bool video_draw(struct player_video *video, pl_tex target, bool direct)
{
    return plico_player_draw_frame(video->vk->gpu, video->renderer, target,
                                   video->stream.frame, video->input, direct);
}

int video_render(struct player_video *video, unsigned char *rgba, uint32_t width, uint32_t height, char *error)
{
    pl_gpu gpu = video->vk->gpu;
    pl_fmt format = pl_find_named_fmt(gpu, "rgba8");
    if (!format || !pl_tex_recreate(gpu, &video->output, pl_tex_params(
        .w = width,
        .h = height,
        .format = format,
        .renderable = true,
        .host_readable = true,
    )))
        goto fail;

    if (!video_draw(video, video->output, false) || !pl_tex_download(gpu, pl_tex_transfer_params(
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
