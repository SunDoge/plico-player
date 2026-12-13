#ifndef PLICO_PLAYER_VIDEO_H
#define PLICO_PLAYER_VIDEO_H

#include <libavformat/avformat.h>
#define PLAYER_ERROR_SIZE 256
#include <libplacebo/renderer.h>
#include <libplacebo/vulkan.h>

struct player_video {
    pl_log log;
    pl_vulkan vk;
    pl_renderer renderer;
    pl_tex input[4];
    pl_tex output;
    struct SwsContext *unpack;
};

struct player_transform;
void video_close(struct player_video *);
bool video_draw(struct player_video *, pl_tex, const AVFrame *, bool direct,
                const struct player_transform *transform,
                const struct pl_color_adjustment *adjust);
#ifdef __linux__
bool video_check_direct_input(pl_gpu, const struct pl_frame *, const AVFrame *);
#endif

#endif
