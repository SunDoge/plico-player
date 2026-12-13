#!/usr/bin/env bash
# Compare both control materials over the same 120 Hz source in a private X11 session.
set -euo pipefail
if [[ ${1:-} != --session ]]; then
    pixi run --locked -e tools bazel run //:cargo -- build --locked --release --features profiling
    report=$(mktemp)
    trap 'rm -f "$report"' EXIT
    timeout 75 xvfb-run -a -s '-screen 0 1920x1080x24' dbus-run-session -- bash "$0" --session "$report" >&2
    cat "$report"
    exit 0
fi
unset WAYLAND_DISPLAY
export XDG_SESSION_TYPE=x11
work=$(mktemp -d)
export XDG_CONFIG_HOME="$work/config"
cleanup() {
    if [[ -n ${pid:-} ]]; then kill "$pid" 2>/dev/null || true; fi
    kill "$wm" 2>/dev/null || true
    rm -rf "$work"
}
xfwm4 --compositor=off >"$work/xfwm.log" 2>&1 &
wm=$!
trap cleanup EXIT
ffmpeg -loglevel error -f lavfi -i testsrc2=s=1920x1080:r=120:d=3 \
    -an -c:v libx264 -preset ultrafast -g 120 "$work/clip.mp4"
ffmpeg -loglevel error -stream_loop 4 -i "$work/clip.mp4" -c copy "$work/bench.mp4"
for glass in false true; do
    echo "Glass controls: $glass" >&2
    export PLICO_TEST_APP_DATA_ROOT="$work/$glass"
    mkdir -p "$PLICO_TEST_APP_DATA_ROOT/data"
    printf '{"playback-v1":{"glass_controls":%s}}\n' "$glass" >"$PLICO_TEST_APP_DATA_ROOT/data/preferences.json"
    PLICO_TRACE_FILE="$work/$glass.json" PLICO_TRACE_FILTER=plico::perf::frame=trace \
        PLICO_GPU_TIMER=1 RUST_LOG=warn "${CARGO_TARGET_DIR:-target}/release/plico-player" "$work/bench.mp4" 2>"$work/$glass.log" &
    pid=$!
    main=$(timeout 8 xdotool search --sync --onlyvisible --pid "$pid" | head -1)
    xdotool windowactivate --sync "$main" key f sleep 1
    xdotool mousemove --window "$main" 555 555 sleep 4 mousemove --window "$main" 660 568 sleep 4 key alt+F4
    wait "$pid" || { cat "$work/$glass.log" >&2; exit 1; }
    grep "^Plico Player:" "$work/$glass.log" >&2
    pid=
done
python3 tools/profile-controls.py "$work/false.json" "$work/true.json" >"$2"
