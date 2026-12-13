#!/usr/bin/env bash
set -euo pipefail
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export PLICO_TEST_APP_DATA_ROOT="$work/data"
export PLICO_TEST_STREAM="$work/network.mp4"
ffmpeg -loglevel error -f lavfi -i testsrc2=s=480x270:r=24:d=12 \
    -c:v libx264 -preset ultrafast -g 24 -movflags +faststart "$PLICO_TEST_STREAM"
ffmpeg -loglevel error -f lavfi \
    -i "color=red:s=320x180:r=24:d=6[a];color=blue:s=320x180:r=24:d=6[b];[a][b]concat=n=2:v=1:a=0" \
    -c:v libx264 -preset ultrafast -g 48 -sc_threshold 0 -hls_time 2 \
    -hls_playlist_type vod -f hls "$work/stream.m3u8"
pixi run --locked -e tools bazel run //:check -- network_playback -- --ignored --nocapture
