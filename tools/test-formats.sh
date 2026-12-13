#!/usr/bin/env bash
set -euo pipefail
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export PLICO_TEST_FORMATS="$work"

clip() {
    local name=$1
    shift
    ffmpeg -hide_banner -loglevel error -f lavfi \
        -i "nullsrc=s=320x240:r=25,geq=lum='if(lt(N,5),81,145)':cb='if(lt(N,5),90,54)':cr='if(lt(N,5),240,34)'" \
        -frames:v 10 -threads 2 "$@" "$work/$name"
}
clip camera.avi -c:v rawvideo -pix_fmt yuyv422
clip capture.avi -c:v rawvideo -pix_fmt uyvy422
clip palette.avi -c:v rawvideo -pix_fmt pal8
clip desktop.avi -c:v rawvideo -pix_fmt bgr24
clip animation.gif -c:v gif
clip master.mov -c:v prores_ks -profile:v 4 -pix_fmt yuv444p10le
clip stream.ts -c:v mpeg2video -bf 2
clip web.webm -c:v libvpx-vp9 -speed 6
clip archive.mkv -c:v ffv1
clip windows.wmv -c:v wmv2
clip flash.flv -c:v flv
clip motion.avi -c:v mjpeg -pix_fmt yuvj422p
clip open.ogv -c:v libtheora
pixi run --locked -e tools bazel run //:check -- playback_format_matrix -- --ignored --nocapture
