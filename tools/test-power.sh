#!/usr/bin/env bash
set -euo pipefail
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export PLICO_TEST_POWER_VIDEO="$work/power.mp4"
ffmpeg -loglevel error -f lavfi -i testsrc2=s=320x180:r=24:d=3     -an -c:v libx264 -preset ultrafast "$PLICO_TEST_POWER_VIDEO"
dbus-run-session --config-file="$PWD/tools/test-session.conf" -- pixi run --locked -e tools bazel run //apps/player:check --     playback_power_lifecycle -- --ignored --nocapture
