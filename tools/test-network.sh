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
export PLICO_TEST_WEB_CAPTIONS="$work/captions.mp4"
printf '1\n00:00:01,000 --> 00:00:04,000\nHello\n\n2\n00:00:06,000 --> 00:00:08,000\nSecond line\n' >"$work/web.srt"
ffmpeg -loglevel error -i "$PLICO_TEST_STREAM" -i "$work/web.srt" \
    -map 0:v -map 1:s -c:v copy -c:s mov_text -movflags +faststart "$PLICO_TEST_WEB_CAPTIONS"
ffmpeg -loglevel error -i "$PLICO_TEST_STREAM" -i "$work/web.srt" \
    -map 0:v -map 1:s -c copy "$work/captions.mkv"
export PLICO_TEST_WEB_PREVIEW="$work/preview.mp4"
ffmpeg -loglevel error -i "$work/stream.m3u8" -c copy -movflags +faststart "$PLICO_TEST_WEB_PREVIEW"
# Bound simultaneous headless Vulkan devices on software renderers.
bazel run //:check -- network_playback -- --ignored --nocapture --test-threads=2
if command -v yt-dlp >/dev/null; then
    NO_PROXY=127.0.0.1 no_proxy=127.0.0.1 bazel run //:check -- web_page_ -- --ignored --nocapture
fi
