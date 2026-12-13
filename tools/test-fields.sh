#!/usr/bin/env bash
set -euo pipefail
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export PLICO_TEST_FIELDS="$work"
export PLICO_TEST_APP_DATA_ROOT="$work/history"
# The same woven picture with three different field-order declarations.
for order in progressive tff bff; do
    flags=()
    if [[ $order != progressive ]]; then
        flags=(-flags +ildct+ilme -top "$([[ $order == tff ]] && echo 1 || echo 0)")
    fi
    ffmpeg -loglevel error -f lavfi \
        -i "nullsrc=s=320x240:r=25,geq=lum='32+176*mod(Y,2)':cb=128:cr=128" \
        -frames:v 6 -c:v mpeg2video -q:v 2 "${flags[@]}" "$work/$order.mkv"
done
# Fine static lines on the left, white edge moving eight pixels per field.
ffmpeg -loglevel error -f lavfi \
    -i "nullsrc=s=320x240:r=25,geq=lum='32+176*if(lt(X,64),mod(Y,2),lt(X,80+16*N+8*mod(Y,2)))':cb=128:cr=128" \
    -frames:v 6 -c:v mpeg2video -q:v 2 -flags +ildct+ilme -top 1 "$work/moving.mkv"
ffmpeg -loglevel error -f lavfi -i testsrc2=s=320x240:r=30000/1001 \
    -frames:v 30 -c:v mpeg2video -flags +ildct+ilme -top 1 "$work/ntsc.mkv"
if [[ -n "${PLICO_TEST_GPU:-}" ]]; then
    ffmpeg -loglevel error -i "$work/progressive.mkv" -c:v libx264 -crf 12 "$work/unmarked.mp4"
fi
bazel run //:check -- deinterlace_fields -- --ignored --nocapture --test-threads=1
