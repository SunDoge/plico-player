#ifndef PLICO_PLAYER_MEDIA_H
#define PLICO_PLAYER_MEDIA_H

#include <stdbool.h>
#include <libavcodec/avcodec.h>
#include <libavformat/avformat.h>

#define PLAYER_ERROR_SIZE 256

struct media_stream {
    AVFormatContext *input;
    AVCodecContext *decoder;
    AVPacket *packet;
    AVFrame *frame;
    int index;
    bool draining;
    int64_t origin;
    int64_t next_pts;
    int64_t current_pts;
};

// Returns 0 when opened, 1 when that stream type is absent, or a negative error.
int media_open(struct media_stream *, const char *path, enum AVMediaType type);
int media_open_with_decoder(struct media_stream *, const char *path, enum AVMediaType type,
    int (*configure)(AVCodecContext *, void *), void *data);
void media_close(struct media_stream *);
int media_next(struct media_stream *);
int media_seek(struct media_stream *, int64_t position_us);
int64_t media_pts(const struct media_stream *);
void media_error(char *out, const char *operation, int result);

#endif
