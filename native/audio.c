#include "media.h"
#include <SDL.h>
#include <libswresample/swresample.h>
#include <stdio.h>
#include <stdlib.h>

#define AUDIO_RATE 48000
#define AUDIO_CHANNELS 2
#define AUDIO_BYTES (AUDIO_CHANNELS * sizeof(float))
#define AUDIO_AHEAD (AUDIO_RATE / 6)

struct player_audio {
    struct media_stream stream;
    SDL_AudioDeviceID device;
    SwrContext *resampler;
    AVChannelLayout input_layout;
    int input_rate;
    enum AVSampleFormat input_format;
    uint8_t *samples;
    unsigned int capacity;
    int count;
    int offset;
    int64_t frame_start;
    int64_t queued_end;
    bool eof;
    bool initialized;
    bool playing;
};

void audio_close(struct player_audio *audio)
{
    if (!audio)
        return;
    if (audio->device)
        SDL_CloseAudioDevice(audio->device);
    av_free(audio->samples);
    av_channel_layout_uninit(&audio->input_layout);
    swr_free(&audio->resampler);
    if (audio->initialized)
        SDL_QuitSubSystem(SDL_INIT_AUDIO);
    media_close(&audio->stream);
    free(audio);
}

struct player_audio *audio_open(const char *path, char *error)
{
    struct player_audio *audio = calloc(1, sizeof(*audio));
    if (!audio) {
        media_error(error, "Allocate audio decoder", AVERROR(ENOMEM));
        return NULL;
    }
    int result = media_open(&audio->stream, path, AVMEDIA_TYPE_AUDIO);
    if (result) {
        if (result < 0)
            media_error(error, "Open audio", result);
        goto fail;
    }

    SDL_SetHint(SDL_HINT_AUDIO_DEVICE_APP_NAME, "plico-player");
    SDL_SetHint(SDL_HINT_NO_SIGNAL_HANDLERS, "1");
    if (SDL_InitSubSystem(SDL_INIT_AUDIO) < 0) {
        snprintf(error, PLAYER_ERROR_SIZE, "Could not initialize audio output: %s", SDL_GetError());
        goto fail;
    }
    audio->initialized = true;
    SDL_AudioSpec spec = {
        .freq = AUDIO_RATE,
        .format = AUDIO_F32SYS,
        .channels = AUDIO_CHANNELS,
        .samples = 512,
    };
    audio->device = SDL_OpenAudioDevice(NULL, 0, &spec, NULL, 0);
    if (!audio->device) {
        snprintf(error, PLAYER_ERROR_SIZE, "Could not open audio output: %s", SDL_GetError());
        goto fail;
    }
    return audio;

fail:
    audio_close(audio);
    return NULL;
}

void audio_play(struct player_audio *audio, int playing)
{
    if (audio->playing != !!playing) {
        SDL_PauseAudioDevice(audio->device, !playing);
        audio->playing = !!playing;
    }
}

int audio_seek(struct player_audio *audio, int64_t position, char *error)
{
    int result = media_seek(&audio->stream, position);
    if (result < 0) {
        media_error(error, "Seek audio", result);
        return result;
    }
    SDL_ClearQueuedAudio(audio->device);
    swr_free(&audio->resampler);
    audio->queued_end = av_rescale(position, AUDIO_RATE, AV_TIME_BASE);
    audio->count = 0;
    audio->offset = 0;
    audio->eof = false;
    return 0;
}

static int resample(struct player_audio *audio)
{
    const AVFrame *frame = audio->stream.frame;
    if (!audio->resampler || audio->input_rate != frame->sample_rate
        || audio->input_format != frame->format
        || av_channel_layout_compare(&audio->input_layout, &frame->ch_layout)) {
        const AVChannelLayout stereo = AV_CHANNEL_LAYOUT_STEREO;
        swr_free(&audio->resampler);
        int result = swr_alloc_set_opts2(&audio->resampler, &stereo, AV_SAMPLE_FMT_FLT, AUDIO_RATE,
            &frame->ch_layout, frame->format, frame->sample_rate, 0, NULL);
        if (result < 0)
            return result;
        result = swr_init(audio->resampler);
        if (result < 0)
            return result;
        audio->input_rate = frame->sample_rate;
        audio->input_format = frame->format;
        av_channel_layout_uninit(&audio->input_layout);
        result = av_channel_layout_copy(&audio->input_layout, &frame->ch_layout);
        if (result < 0)
            return result;
    }

    int maximum = swr_get_out_samples(audio->resampler, frame->nb_samples);
    if (maximum < 0)
        return maximum;
    av_fast_malloc(&audio->samples, &audio->capacity, (size_t) maximum * AUDIO_BYTES);
    if (!audio->samples)
        return AVERROR(ENOMEM);

    const int64_t time = media_pts(&audio->stream);
    const int64_t delay = swr_get_delay(audio->resampler, AUDIO_RATE);
    audio->frame_start = av_rescale(time, AUDIO_RATE, AV_TIME_BASE) - delay;
    audio->offset = 0;
    int count = swr_convert(audio->resampler, &audio->samples, maximum,
        (const uint8_t **) frame->extended_data, frame->nb_samples);
    if (count < 0)
        return count;
    audio->count = count;
    return 0;
}

int64_t audio_tick(struct player_audio *audio, int muted, char *error)
{
    const float silence[512 * AUDIO_CHANNELS] = {0};
    int remaining = AUDIO_AHEAD - (int)(SDL_GetQueuedAudioSize(audio->device) / AUDIO_BYTES);
    while (remaining > 0 && !audio->eof) {
        if (audio->offset >= audio->count) {
            int result = media_next(&audio->stream);
            if (!result) {
                audio->eof = true;
                break;
            }
            if (result > 0)
                result = resample(audio);
            if (result < 0) {
                media_error(error, "Decode or resample audio", result);
                return -1;
            }
            if (!audio->count)
                continue;
        }

        int64_t delta = audio->frame_start + audio->offset - audio->queued_end;
        if (delta < 0) {
            int available = audio->count - audio->offset;
            audio->offset += -delta < available ? (int)-delta : available;
            continue;
        }

        const void *pcm = silence;
        int count = remaining < 512 ? remaining : 512;
        if (delta > 0) {
            if (delta < count)
                count = (int)delta;
        } else {
            int available = audio->count - audio->offset;
            if (available < count)
                count = available;
            if (!muted)
                pcm = audio->samples + (size_t) audio->offset * AUDIO_BYTES;
            audio->offset += count;
        }

        if (SDL_QueueAudio(audio->device, pcm, count * AUDIO_BYTES) < 0) {
            snprintf(error, PLAYER_ERROR_SIZE, "Could not write audio: %s", SDL_GetError());
            return -1;
        }
        audio->queued_end += count;
        remaining -= count;
    }

    int64_t queued = SDL_GetQueuedAudioSize(audio->device) / AUDIO_BYTES;
    if (audio->eof && !queued)
        return -1;
    return av_rescale(audio->queued_end - queued, AV_TIME_BASE, AUDIO_RATE);
}
