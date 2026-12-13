#!/usr/bin/env bash
set -euo pipefail
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
for pattern in test lines detail; do
    case "$pattern" in
        test) source='testsrc2=s=1920x1080:r=24' ;;
        lines) source="nullsrc=s=1920x1080:r=24,geq=lum='if(lt(mod(X+2*Y,55),4),24,224)':cb=128:cr=128" ;;
        detail) source='mandelbrot=size=1280x720:rate=24,format=yuv420p' ;;
    esac
    echo "Testing $pattern"
    export PLICO_TEST_VIDEO="$work/$pattern.mp4"
    ffmpeg -v error -f lavfi -i "$source" -frames:v 4 \
        -c:v libx264 -preset fast -pix_fmt yuv420p "$PLICO_TEST_VIDEO"
    bazel run //:check -- --release compare_anime4k_wgsl -- --ignored --nocapture
done
