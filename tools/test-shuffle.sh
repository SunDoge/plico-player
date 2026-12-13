#!/usr/bin/env bash
set -euo pipefail
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export PLICO_TEST_APP_DATA_ROOT="$work/history"
export PLICO_TEST_VIDEO="$work/short.mp4"
ffmpeg -loglevel error -f lavfi -i testsrc2=size=320x180:rate=24:duration=0.75 \
    -c:v libx264 -preset ultrafast "$PLICO_TEST_VIDEO"
pixi run --locked -e tools bazel run //:check -- shuffled_video_queue -- --ignored --nocapture
