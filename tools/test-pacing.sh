#!/usr/bin/env bash
set -euo pipefail
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export PLICO_TEST_APP_DATA_ROOT="$work/data"
export PLICO_TEST_PACING="$work/pacing.mp4"
ffmpeg -loglevel error -f lavfi -i testsrc2=s=480x270:r=120:d=3 \
    -c:v libx264 -preset ultrafast -g 120 -pix_fmt yuv420p "$PLICO_TEST_PACING"
pixi run --locked -e tools bazel run //:check -- high_rate_frame_pacing -- --ignored --nocapture
