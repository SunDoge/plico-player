#!/usr/bin/env bash
set -euo pipefail
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export PLICO_TEST_HDR="$work"
for transfer in smpte2084 arib-std-b67 bt709; do
    primaries=bt2020
    matrix=bt2020nc
    if [[ $transfer == bt709 ]]; then
        primaries=bt709
        matrix=bt709
    fi
    # Uniform neutral bars spanning limited-range 10-bit black through white.
    ffmpeg -hide_banner -loglevel error -f lavfi \
        -i "nullsrc=s=640x360:r=24,format=yuv420p10le,geq=lum='64+floor(X/40)*58':cb=512:cr=512" \
        -frames:v 6 -c:v libx265 -preset ultrafast -x265-params "log-level=error:pools=2:transfer=$transfer:colorprim=$primaries:colormatrix=$matrix" \
        -colorspace "$matrix" -color_trc "$transfer" -color_primaries "$primaries" \
        -color_range tv "$work/$transfer.mp4"
done
pixi run --locked -e tools bazel run //:check -- hdr_ramps -- --ignored --nocapture
