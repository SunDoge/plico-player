#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
bin="$PWD/experiments/bazel/bazel-bin"
ff="$bin/ffmpeg-sdk/lib"
pl="$bin/placebo-sdk/lib"
for file in "$ff/pkgconfig/libavcodec.pc" "$pl/pkgconfig/libplacebo.pc"; do
    if [[ ! -f $file ]]; then
        echo "Build //:media in experiments/bazel first" >&2
        exit 1
    fi
done
export PKG_CONFIG_PATH="$ff/pkgconfig:$pl/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
export LD_LIBRARY_PATH="$ff:$pl${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
exec "$@"
