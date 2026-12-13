#!/usr/bin/env bash
# Verify actual window manager state, not just the requested effects.
set -euo pipefail
if [[ ${1:-} != --session ]]; then
    if [[ -z ${PLICO_TEST_PLAYER:-} ]]; then
        pixi run --locked -e tools bazel run //:cargo -- build --locked -p plico-player
    fi
    exec timeout 35 xvfb-run -a -s '-screen 0 1920x1080x24' dbus-run-session -- bash "$0" --session
fi
unset WAYLAND_DISPLAY
export XDG_SESSION_TYPE=x11
work=$(mktemp -d)
export PLICO_TEST_APP_DATA_ROOT="$work/data" XDG_CONFIG_HOME="$work/config"
cleanup() {
    if [[ -n ${pid:-} ]]; then kill "$pid" 2>/dev/null || true; fi
    kill "$wm" 2>/dev/null || true
    rm -rf "$work"
}
xfwm4 --compositor=off &
wm=$!
trap cleanup EXIT
timeout 6 bash -c 'until xprop -root _NET_SUPPORTING_WM_CHECK | grep -q "window id"; do sleep .1; done'
ffmpeg -loglevel error -f lavfi -i testsrc2=s=800x450:r=24:d=15 \
    -an -c:v libx264 -preset ultrafast "$work/video.mp4"
ffmpeg -loglevel error -f lavfi -i testsrc2=s=720x576:r=24:d=15 -vf setsar=16/15 \
    -an -c:v libx264 -preset ultrafast "$work/pal.mp4"
"${PLICO_TEST_PLAYER:-${CARGO_TARGET_DIR:-target}/debug/plico-player}" "$work/video.mp4" "$work/pal.mp4" &
pid=$!
main=$(timeout 8 xdotool search --sync --onlyvisible --pid "$pid" | head -1)
xdotool windowactivate --sync "$main"
expect_state() {
    local state
    for _ in {1..60}; do
        state=$(xprop -id "$main" _NET_WM_STATE)
        if [[ $state == *"_NET_WM_STATE_$1"* ]]; then
            if [[ $2 == on ]]; then return; fi
        elif [[ $2 == off ]]; then
            return
        fi
        sleep .05
    done
    echo "Expected $1 $2, got $state" >&2
    exit 1
}
expect_state ABOVE off
xdotool key ctrl+t
expect_state ABOVE on
xdotool key ctrl+shift+m
expect_state MAXIMIZED_VERT on
expect_state MAXIMIZED_HORZ on
expect_state ABOVE on
xdotool key ctrl+shift+m
expect_state MAXIMIZED_VERT off
expect_state MAXIMIZED_HORZ off
expect_state ABOVE on
xdotool key ctrl+t
expect_state ABOVE off
echo "Window stacking and maximize/restore passed"

expect_size() {
    local actual
    for _ in {1..50}; do
        actual=$(xdotool getwindowgeometry "${2:-$main}" | awk '/Geometry:/ {print $2}')
        if [[ $actual == "$1" ]]; then return; fi
        sleep .05
    done
    echo "Expected $1, got $actual" >&2
    exit 1
}
expect_size 960x620
xdotool key space ctrl+9
expect_size 960x540
xdotool key ctrl+1
expect_size 800x450
# Consecutive requests while paused must measure the last completed layout.
xdotool key t sleep .3 key ctrl+1
expect_size 1112x618
xdotool key ctrl+shift+1
expect_size 712x393
xdotool key t sleep .3 key ctrl+1
expect_size 800x450
xdotool key r sleep .4 key ctrl+1
expect_size 450x800
xdotool key ctrl+shift+1
expect_size 390x400
xdotool key ctrl+2
expect_size 547x972
echo "Video fit, rotated native pixels, half size and display cap passed"

xdotool key ctrl+p
mini=$(timeout 5 xdotool search --sync --onlyvisible --name 'Plico Player .* Mini' | head -1)
expect_size 270x480 "$mini"
xdotool windowactivate --sync "$mini" key r
expect_size 480x270 "$mini"
xdotool windowsize "$mini" 640 360 sleep .3 key r
expect_size 360x640 "$mini"
xdotool key Page_Down
expect_size 640x480 "$mini"
expect_size 547x972
xdotool key Escape sleep .4 windowactivate --sync "$main"
echo "Mini window rotation preserves manual size and main window geometry"

if command -v xclip >/dev/null && command -v gdbus >/dev/null; then
    metadata() {
        gdbus call --session --dest "org.mpris.MediaPlayer2.plico_player.instance$pid" \
            --object-path /org/mpris/MediaPlayer2 --method org.freedesktop.DBus.Properties.Get \
            org.mpris.MediaPlayer2.Player Metadata
    }
    cp "$work/video.mp4" "$work/pasted clip.mp4"
    printf 'file://%s/pasted%%20clip.mp4' "$work" | xclip -selection clipboard
    xdotool key ctrl+u sleep .3 key ctrl+v sleep .3
    printf 'sentinel' | xclip -selection clipboard
    xdotool key ctrl+a ctrl+c sleep .2
    [[ $(xclip -selection clipboard -o) == "file://$work/pasted%20clip.mp4" ]]
    [[ $(metadata) == *pal.mp4* ]]
    xdotool key Escape sleep .3 key ctrl+v
    for _ in {1..60}; do
        if [[ $(metadata) == *pasted* ]]; then break; fi
        sleep .05
    done
    [[ $(metadata) == *pasted* ]]
    echo "Clipboard opens local URI outside the URL editor only"
fi
