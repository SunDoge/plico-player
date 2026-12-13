#!/usr/bin/env bash
set -euo pipefail
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export PLICO_TEST_REPLAYGAIN="$work"
ffmpeg -loglevel error -f lavfi -i sine=frequency=1000:sample_rate=48000:duration=1 \
    -c:a flac "$work/plain.flac"
ffmpeg -loglevel error -i "$work/plain.flac" -c copy \
    -metadata REPLAYGAIN_TRACK_GAIN="-6.02 dB" \
    -metadata REPLAYGAIN_ALBUM_GAIN="-12.04 dB" "$work/tagged.flac"
ffmpeg -loglevel error -i "$work/plain.flac" -map 0:a -map 0:a -c copy \
    -metadata:s:a:0 REPLAYGAIN_TRACK_GAIN="+6.02 dB" \
    -metadata:s:a:0 REPLAYGAIN_TRACK_PEAK="0.8" \
    -metadata:s:a:1 REPLAYGAIN_TRACK_GAIN="-6.02 dB" "$work/dual.mka"
ffmpeg -loglevel error -f lavfi -i "aevalsrc=0.8*cos(40*PI*t)|-0.2*cos(40*PI*t):s=48000:d=1" -c:a flac "$work/peak.flac"
bazel run //:check -- replaygain_pcm -- --ignored --nocapture
