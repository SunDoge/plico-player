#!/usr/bin/env bash
# Fixed local input. Separate processes keep software Vulkan initialization
# from changing the hardware baseline. Iteration zero primes the shared cache.
set -euo pipefail
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export PLICO_TEST_VIDEO="$work/clip.mp4"
ffmpeg -loglevel error -f lavfi -i color=0x283a58:s=640x360:d=1 \
    -c:v libx264 -preset ultrafast "$PLICO_TEST_VIDEO"
for case in software_startup_costs video_startup_costs; do
    pixi run --locked -e tools bazel run //:check -- "$case" -- --ignored --nocapture
done
