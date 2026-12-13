#!/usr/bin/env bash
# Additional encoders are only needed to generate these integration fixtures.
set -euo pipefail
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export PLICO_TEST_APP_DATA_ROOT="$work/history"
unset PLICO_TEST_PORTRAIT

run_case() {
    pixi run --locked -e tools bazel run //:check -- "$1" -- --ignored --nocapture
}

for codec in hevc av1; do
    args=(-c:v libx265 -preset ultrafast -x265-params log-level=error:pools=4)
    if [[ $codec == av1 ]]; then
        args=(-c:v libaom-av1 -cpu-used 8 -threads 8 -row-mt 1 -crf 26)
    fi
    for format in yuv420p yuv420p10le; do
        echo "Testing $codec / $format"
        export PLICO_TEST_VIDEO="$work/$codec-$format.mp4"
        ffmpeg -hide_banner -loglevel error -f lavfi \
            -i "nullsrc=s=1280x720:r=30,geq=lum='if(mod(N,2),145,81)':cb='if(mod(N,2),54,90)':cr='if(mod(N,2),34,240)'" \
            -frames:v 30 "${args[@]}" -pix_fmt "$format" -colorspace smpte170m -color_range tv "$PLICO_TEST_VIDEO"
        run_case software_decode_and_rewind
        if [[ -n "${PLICO_TEST_GPU:-}" ]]; then
            run_case libplacebo_maps
        fi
        if [[ -n "${PLICO_TEST_FALLBACK_GPU:-}" ]]; then
            PLICO_TEST_GPU="$PLICO_TEST_FALLBACK_GPU" run_case unsupported_codec_uses
        fi
    done
done
