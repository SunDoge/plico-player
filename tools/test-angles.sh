#!/usr/bin/env bash
# A multicamera clip with two hardware-capable streams, one software-only
# stream, and a short alternate take to exercise rollback after a failed seek.
set -euo pipefail
work=$(mktemp -d)
export PLICO_TEST_ANGLES="$work/angles.mkv"
export PLICO_TEST_APP_DATA_ROOT="$work/data"
if [[ $(uname) == Darwin ]]; then
    trap 'rm -rf "$work"' EXIT
else
    export PULSE_SINK="plico_angles_$$"
    module=$(pactl load-module module-null-sink sink_name="$PULSE_SINK" rate=48000 channels=2)
    trap 'pactl unload-module "$module" || true; rm -rf "$work"' EXIT
    export ALSA_CONFIG_PATH="$work/alsa"
    printf '<confdir:alsa.conf>\npcm.!default { type pulse device "%s" }\n' "$PULSE_SINK" >"$ALSA_CONFIG_PATH"
fi
ffmpeg -loglevel error -f lavfi -i color=red:s=640x360:r=24:d=12 \
    -f lavfi -i color=lime:s=480x270:r=24:d=12 \
    -f lavfi -i color=blue:s=320x180:r=24:d=12 \
    -f lavfi -i color=white:s=320x180:r=24:d=1 \
    -f lavfi -i sine=frequency=660:duration=12 \
    -map 0:v -map 1:v -map 2:v -map 3:v -map 4:a \
    -metadata:s:v:0 title=Stage -metadata:s:v:1 title=Overhead \
    -metadata:s:v:2 title=Audience -metadata:s:v:3 title=Intro \
    -disposition:v:0 default -c:v libx264 -preset ultrafast -g 24 -c:v:2 ffv1 \
    -c:a pcm_s16le "$PLICO_TEST_ANGLES"
printf '1\n00:00:00,000 --> 00:00:11,000\nAll cameras\n' >"$work/angles.srt"
bazel run //:check -- video_angle -- --ignored --nocapture
