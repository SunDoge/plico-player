#!/usr/bin/env bash
set -euo pipefail
# Also run against a Pixi-provided FFmpeg/libplacebo without the Linux SDK.
runner=(pixi run --locked -e tools bazel run //:check --)
if [[ ${1:-} == --cargo ]]; then
    runner=(cargo test --locked -p plico-player)
    if [[ $(uname -s) == Darwin && ! -r "${VK_ADD_DRIVER_FILES:-}" ]]; then
        echo 'Missing MoltenVK driver manifest. Run pixi run --locked test-video.' >&2
        exit 1
    fi
fi
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export PLICO_TEST_VIDEO="$work/alternating.mp4"
export PLICO_TEST_APP_DATA_ROOT="$work/history"
ffmpeg -hide_banner -loglevel error \
  -f lavfi -i "nullsrc=s=1280x720:r=30,geq=lum='if(mod(N,2),145,81)':cb='if(mod(N,2),54,90)':cr='if(mod(N,2),34,240)'" \
  -frames:v 30 -c:v libx264 -preset fast -pix_fmt yuv420p \
  -colorspace smpte170m -color_range tv "$PLICO_TEST_VIDEO"

export PLICO_TEST_PORTRAIT="$work/portrait.mp4"
ffmpeg -loglevel error -f lavfi \
    -i "color=blue:s=640x360:d=2,drawbox=x=140:y=0:w=180:h=360:c=red:t=fill,drawbox=x=320:y=0:w=180:h=360:c=lime:t=fill" \
    -c:v libx264 -pix_fmt yuv420p "$work/borders.mp4"
ffmpeg -loglevel error -display_rotation:v:0 90 -i "$work/borders.mp4" -c copy "$PLICO_TEST_PORTRAIT"

export PLICO_TEST_PAL="$work/pal.mp4"
ffmpeg -loglevel error -f lavfi -i "testsrc2=s=720x576:r=25:d=1,setsar=64/45" \
    -c:v libx264 -preset ultrafast -pix_fmt yuv420p "$PLICO_TEST_PAL"

for case in anamorphic_pal portrait_crop zoom_png software_decode_and_rewind video_tools_loop playlist_advances sleep_timer_playback series_plays_from_middle; do
    "${runner[@]}" "$case" -- --ignored --nocapture
done
if [[ -n "${PLICO_TEST_GPU:-}" ]]; then
    "${runner[@]}" libplacebo_maps -- --ignored --nocapture
fi
