#include "media.h"
#include <stdio.h>

int media_open(struct media_stream *stream, const char *path, enum AVMediaType type)
{
    return media_open_with_decoder(stream, path, type, NULL, NULL);
}

int media_open_with_decoder(struct media_stream *stream, const char *path, enum AVMediaType type,
                            int (*configure)(AVCodecContext *, void *), void *data)
{
    int result = avformat_open_input(&stream->input, path, NULL, NULL);
    if (result < 0)
        return result;

    result = avformat_find_stream_info(stream->input, NULL);
    if (result < 0)
        return result;

    const AVCodec *codec = NULL;
    result = av_find_best_stream(stream->input, type, -1, -1, &codec, 0);
    if (result == AVERROR_STREAM_NOT_FOUND)
        return 1;
    if (result < 0)
        return result;

    stream->index = result;
    stream->origin = stream->input->start_time == AV_NOPTS_VALUE ? 0 : stream->input->start_time;
    stream->decoder = avcodec_alloc_context3(codec);
    stream->packet = av_packet_alloc();
    stream->frame = av_frame_alloc();
    if (!stream->decoder || !stream->packet || !stream->frame)
        return AVERROR(ENOMEM);

    result = avcodec_parameters_to_context(stream->decoder,
        stream->input->streams[stream->index]->codecpar);
    if (result < 0)
        return result;
    if (type == AVMEDIA_TYPE_VIDEO)
        stream->decoder->thread_count = 4;

    if (configure) {
        result = configure(stream->decoder, data);
        if (result < 0)
            return result;
    }
    return avcodec_open2(stream->decoder, codec, NULL);
}

void media_close(struct media_stream *stream)
{
    av_frame_free(&stream->frame);
    av_packet_free(&stream->packet);
    avcodec_free_context(&stream->decoder);
    avformat_close_input(&stream->input);
}

static int64_t frame_pts(const struct media_stream *stream)
{
    if (stream->frame->best_effort_timestamp == AV_NOPTS_VALUE)
        return stream->next_pts;
    const AVStream *track = stream->input->streams[stream->index];
    return av_rescale_q(stream->frame->best_effort_timestamp, track->time_base, AV_TIME_BASE_Q)
        - stream->origin;
}

int64_t media_pts(const struct media_stream *stream)
{
    return stream->current_pts;
}

int media_next(struct media_stream *stream)
{
    for (;;) {
        int result = avcodec_receive_frame(stream->decoder, stream->frame);
        if (!result) {
            const AVStream *track = stream->input->streams[stream->index];
            int64_t step = av_rescale_q(stream->frame->duration, track->time_base, AV_TIME_BASE_Q);
            if (step <= 0 && stream->frame->sample_rate > 0)
                step = av_rescale(stream->frame->nb_samples, AV_TIME_BASE, stream->frame->sample_rate);
            if (step <= 0)
                step = 33333;
            stream->current_pts = frame_pts(stream);
            stream->next_pts = stream->current_pts + step;
            return 1;
        }
        if (result == AVERROR_EOF)
            return 0;
        if (result != AVERROR(EAGAIN) || stream->draining)
            return result;

        while ((result = av_read_frame(stream->input, stream->packet)) >= 0) {
            if (stream->packet->stream_index == stream->index)
                break;
            av_packet_unref(stream->packet);
        }
        if (result == AVERROR_EOF)
            stream->draining = true;
        else if (result < 0)
            return result;
        result = avcodec_send_packet(stream->decoder, stream->draining ? NULL : stream->packet);
        av_packet_unref(stream->packet);
        if (result < 0)
            return result;
    }
}

int media_seek(struct media_stream *stream, int64_t position_us)
{
    const AVStream *track = stream->input->streams[stream->index];
    int64_t position = av_rescale_q(position_us + stream->origin, AV_TIME_BASE_Q, track->time_base);
    int result = av_seek_frame(stream->input, stream->index, position, AVSEEK_FLAG_BACKWARD);
    if (result < 0)
        return result;
    avcodec_flush_buffers(stream->decoder);
    stream->draining = false;
    stream->next_pts = position_us;
    return 0;
}

void media_error(char *out, const char *operation, int result)
{
    char message[AV_ERROR_MAX_STRING_SIZE];
    av_strerror(result, message, sizeof(message));
    snprintf(out, PLAYER_ERROR_SIZE, "%s: %s", operation, message);
}
