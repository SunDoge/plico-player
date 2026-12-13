#!/usr/bin/env bash
# Use a private PulseAudio output so the test tones don't play through speakers.
set -euo pipefail
work=$(mktemp -d)
module=
cleanup() {
    if [[ -n "$module" ]]; then pactl unload-module "$module" || true; fi
    rm -rf "$work"
}
trap cleanup EXIT
export PLICO_TEST_MUSIC="$work"
export PLICO_TEST_APP_DATA_ROOT="$work/history"
export PULSE_SINK="plico_test_$$"
module=$(pactl load-module module-null-sink sink_name="$PULSE_SINK" rate=48000 channels=2)
export ALSA_CONFIG_PATH="$work/alsa"
printf '<confdir:alsa.conf>\npcm.!default { type pulse device "%s" }\n' "$PULSE_SINK" >"$ALSA_CONFIG_PATH"
ffmpeg -loglevel error -f lavfi -i sine=frequency=440:duration=4 \
    -f lavfi -i testsrc2=size=300x300:rate=1:duration=1 -map 0:a -map 1:v \
    -c:a libmp3lame -c:v mjpeg -disposition:v attached_pic \
    -metadata title="Late summer" -metadata artist="Plico" \
    -metadata album="Field recordings" "$work/song.mp3"
ffmpeg -loglevel error -f lavfi -i testsrc2=size=320x180:rate=24:duration=2 \
    -c:v libx264 -preset ultrafast "$work/clip.mp4"
ffmpeg -loglevel error -f lavfi -i sine=frequency=880:duration=2 -c:a flac "$work/plain.flac"
bazel run //:check -- split_web_playback -- --ignored --nocapture
printf '[00:00.00]First line\n[00:01.90]Second line\n' >"$work/song.lrc"
bazel run //:check -- music_pause_on_open -- --ignored --nocapture
bazel run //:check -- music_mixed_queue -- --ignored --nocapture
ffmpeg -loglevel error -f lavfi -i "aevalsrc=0.3*sin(2*PI*440*t)*not(between(t\\,0.1\\,0.99999)):s=48000:d=3" -c:a pcm_s16le "$work/sync.wav"
bazel run //:check -- audio_delay_moves -- --ignored --nocapture
ffmpeg -loglevel error -i "$work/clip.mp4" -i "$work/sync.wav" -i "$work/plain.flac" \
    -map 0:v -map 1:a -map 2:a -c copy "$work/sync.mkv"
bazel run //:check -- paused_audio_sync -- --ignored --nocapture
bazel run //:check -- repeat_preserves_audio_and_caption_timing -- --ignored --nocapture
bazel run //:check -- playlist_switches_keep_audio -- --ignored --nocapture
bazel run //:check -- equalizer_after_retime -- --ignored --nocapture
ffmpeg -loglevel error -f lavfi -i sine=frequency=440:duration=3 \
    -f lavfi -i sine=frequency=880:duration=3 -map 0:a -map 1:a \
    -metadata:s:a:0 language=eng -metadata:s:a:1 language=jpn \
    -disposition:a:0 default -disposition:a:1 0 -c:a flac "$work/english-first.mka"
ffmpeg -loglevel error -i "$work/english-first.mka" -map 0:a:1 -map 0:a:0 \
    -c copy "$work/japanese-first.mka"
printf '1\n00:00:00,000 --> 00:00:02,000\nLine one\n' > "$work/episode.srt"
ffmpeg -loglevel error -i "$work/clip.mp4" -i "$work/english-first.mka" -i "$work/episode.srt" \
    -map 0:v -map 1:a -map 2:s -map 2:s -metadata:s:s:0 language=zho \
    -metadata:s:s:1 language=eng -c copy "$work/episode1.mkv"
ffmpeg -loglevel error -i "$work/episode1.mkv" -map 0:v -map 0:a:1 -map 0:a:0 \
    -map 0:s:1 -map 0:s:0 -c copy "$work/episode2.mkv"
bazel run //:check -- queue_languages_ -- --ignored --nocapture
bazel run //:check -- preferred_audio_follows -- --ignored --nocapture
ffmpeg -loglevel error -f lavfi -i sine=frequency=660:duration=0.25 "$work/short.wav"
bazel run //:check -- external_audio_ -- --ignored --nocapture
ffmpeg -loglevel error -f lavfi -i testsrc2=size=480x270:rate=24:duration=12 \
    -f lavfi -i sine=frequency=440:duration=12 -f lavfi -i sine=frequency=880:duration=12 \
    -map 0:v -map 1:a -map 2:a -metadata:s:a:0 language=eng -metadata:s:a:1 language=jpn \
    -c:v libx264 -preset ultrafast -g 24 -c:a aac -movflags +faststart "$work/first.mp4"
export PLICO_TEST_AUDIO="$work/first.mp4"
bazel run //:check -- video_hold_with_audio -- --ignored --nocapture
ffmpeg -loglevel error -f lavfi -i testsrc2=s=480x270:r=120:d=3 -i "$work/sync.wav" \
    -c:v libx264 -preset ultrafast -g 120 -c:a aac "$work/pacing.mp4"
PLICO_TEST_AUDIO_CLOCK=1 PLICO_TEST_PACING="$work/pacing.mp4" \
    bazel run //:check -- high_rate_frame_pacing -- --ignored --nocapture
ffmpeg -loglevel error -f lavfi -i testsrc2=s=320x240:r=25:d=3 -i "$work/sync.wav" \
    -c:v mpeg2video -flags +ildct+ilme -top 1 -c:a pcm_s16le -t 3 "$work/fields.mkv"
PLICO_TEST_AUDIO_CLOCK=1 PLICO_TEST_PACING="$work/fields.mkv" \
    bazel run //:check -- interlaced_audio_pacing -- --ignored --nocapture
bazel run //:check -- cpal_speed_clock_after_seek -- --ignored --nocapture
ffmpeg -loglevel error -i "$work/first.mp4" -map 0:v -map 0:a:1 -map 0:a:0 \
    -c copy -movflags +faststart "$work/second.mp4"
bazel run //:check -- retry_paused_with_reordered -- --ignored --nocapture
# Record the second endpoint's actual PCM, still routing only to the private sink.
cat >>"$ALSA_CONFIG_PATH" <<ALSA
pcm.plico_capture {
  type file
  slave.pcm "default"
  file "$work/output.raw"
  format "raw"
  hint { show on description "Plico capture device" }
}
ALSA
bazel run //:check -- switch_output_device -- --ignored --nocapture
ffmpeg -loglevel error -f lavfi -i 'aevalsrc=0|0|0.4*sin(2*PI*440*t)|0|0|0:c=5.1:s=48000:d=1' "$work/center.wav"
bazel run //:check -- surround_center_reaches -- --ignored --nocapture
