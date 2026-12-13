#!/usr/bin/env bash
# Run inside a private desktop session. No media keys go to the user's player.
set -euo pipefail
if [[ ${1:-} != --session ]]; then
    if [[ -z ${PLICO_TEST_PLAYER:-} ]]; then
        pixi run --locked -e tools bazel run //:cargo -- build --locked -p plico-player
    fi
    exec timeout 45 xvfb-run -a dbus-run-session --config-file="$PWD/tools/test-session.conf" -- bash "$0" --session
fi
unset WAYLAND_DISPLAY
export XDG_SESSION_TYPE=x11
work=$(mktemp -d)
export PLICO_TEST_APP_DATA_ROOT="$work/data"
cleanup() {
    if [[ -n ${pid:-} ]]; then kill "$pid" 2>/dev/null || true; fi
    if [[ -n ${cover:-} ]]; then kill "$cover" 2>/dev/null || true; fi
    if [[ -n ${monitor:-} ]]; then kill "$monitor" 2>/dev/null || true; fi
    rm -rf "$work"
}
trap cleanup EXIT
ffmpeg -loglevel error -f lavfi -i testsrc2=s=320x180:r=24:d=30 \
    -an -c:v libx264 -preset ultrafast "$work/first.mp4"
ffmpeg -loglevel error -i "$work/first.mp4" -c copy -metadata title="Second clip" \
    -metadata artist="Plico" -metadata album="Examples" "$work/second.mp4"
"${PLICO_TEST_PLAYER:-${CARGO_TARGET_DIR:-target}/debug/plico-player}" "$work/first.mp4" "$work/second.mp4" &
pid=$!
name=org.mpris.MediaPlayer2.plico_player.instance$pid
path=/org/mpris/MediaPlayer2
iface=org.mpris.MediaPlayer2.Player
call() {
    gdbus call --session --dest "$name" --object-path "$path" --method "$@"
}
player() { local method=$1; shift; call "$iface.$method" "$@" >/dev/null; }
set_property() { call org.freedesktop.DBus.Properties.Set "$iface" "$@" >/dev/null; }
expect() {
    local actual
    for _ in {1..120}; do
        actual=$(call org.freedesktop.DBus.Properties.Get "$iface" "$1" 2>/dev/null || true)
        if [[ "$actual" == *"$2"* ]]; then return; fi
        sleep .05
    done
    echo "Expected $1 to contain $2, got $actual" >&2
    exit 1
}

expect PlaybackStatus Playing
expect Metadata first.mp4
expect CanGoNext true
if [[ ${PLICO_TEST_CURSOR:-} == 1 ]]; then
    cc tools/test-cursor.c -o "$work/cursor" -lX11 -lXfixes
    main=$(timeout 4 xdotool search --sync --onlyvisible --pid "$pid" | head -1)
    expect_cursor() {
        local actual
        for _ in {1..60}; do
            actual=$("$work/cursor")
            if [[ "$actual" == "$1" ]]; then return; fi
            sleep .05
        done
        echo "Expected $1 pointer, got $actual" >&2
        exit 1
    }
    xdotool windowfocus "$main" mousemove --window "$main" 410 310
    expect_cursor visible
    expect_cursor hidden
    xdotool mousemove --window "$main" 411 310
    expect_cursor visible
    expect_cursor hidden
    player Pause
    expect PlaybackStatus Paused
    expect_cursor visible
    player Play
    expect PlaybackStatus Playing
    expect_cursor hidden
    xdotool mousemove --window "$main" 480 580
    expect_cursor visible
    echo "Idle pointer controls passed"
fi
if [[ ${PLICO_TEST_VISIBILITY:-} == 1 ]]; then
    cover_video() {
        xmessage -geometry 1600x1200+0+0 'Cover video' >/dev/null 2>&1 &
        cover=$!
        timeout 4 xdotool search --sync --onlyvisible --name "^xmessage$" >/dev/null
    }
    reveal_video() {
        kill "$cover"
        wait "$cover" || true
        unset cover
    }
    # Disabled by default, even for a completely covered window.
    main=$(timeout 4 xdotool search --sync --onlyvisible --pid "$pid" | head -1)
    cover_video
    sleep .4
    expect PlaybackStatus Playing
    reveal_video
    # This private display uses the initial 960x620 logical window at 1x.
    xdotool windowfocus "$main" key ctrl+comma sleep .4 mousemove --window "$main" 680 204 click 1 sleep .3 key Escape
    xdotool key ctrl+p
    mini=$(timeout 5 xdotool search --sync --onlyvisible --name 'Plico Player .* Mini' | head -1)
    cover_video
    xdotool windowraise "$mini"
    sleep .5
    expect PlaybackStatus Playing
    reveal_video
    xdotool windowfocus "$mini" key Escape sleep .5
    cover_video
    expect PlaybackStatus Paused
    paused=$(call org.freedesktop.DBus.Properties.Get "$iface" Position)
    sleep .25
    test "$paused" = "$(call org.freedesktop.DBus.Properties.Get "$iface" Position)"
    reveal_video
    expect PlaybackStatus Playing

    # Even an idempotent manual Pause must disarm automatic resume.
    cover_video
    expect PlaybackStatus Paused
    player Pause
    player SetPosition "$path/track/1" 2000000
    expect Position "int64 2000000>"
    reveal_video
    sleep .4
    expect PlaybackStatus Paused
    expect Position "int64 2000000>"

    # Covering an already paused video must not arm resume either.
    cover_video
    sleep .25
    reveal_video
    sleep .4
    expect PlaybackStatus Paused
    player Play
    expect PlaybackStatus Playing
    cover_video
    expect PlaybackStatus Paused
    player Play
    expect PlaybackStatus Playing
    sleep .3
    expect PlaybackStatus Playing
    reveal_video
    echo "Window visibility controls passed"
fi
gdbus monitor --session --dest "$name" >"$work/events" &
monitor=$!
for _ in {1..100}; do
    if grep -q "$name" "$work/events"; then break; fi
    sleep .02
done
player Pause
player Pause
expect PlaybackStatus Paused
player SetPosition "$path/track/1" 6000000
expect Position "int64 6000000>"
player Seek 1000000
expect Position "int64 7000000>"
set_property Volume '<0.25>'
set_property Rate '<1.5>'
expect Volume '<0.25>'
expect Rate '<1.5>'
if [[ ${PLICO_TEST_SHORTCUTS:-} == 1 ]]; then
    main=$(timeout 4 xdotool search --sync --onlyvisible --pid "$pid" | head -1)
    # Seek from the main picture and back from the mini window. The
    # private bus reports the actual paused decoder position.
    xdotool windowfocus "$main" mousemove --window "$main" 220 180 sleep .2
    xdotool keydown Shift click 4 keyup Shift
    expect Position "int64 12000000>"
    expect Volume '<0.25>'
    xdotool key ctrl+p
    mini=$(timeout 5 xdotool search --sync --onlyvisible --name 'Plico Player .* Mini' | head -1)
    xdotool windowfocus "$mini" mousemove --window "$mini" 120 90 sleep .3
    xdotool keydown Shift click 5 keyup Shift
    expect Position "int64 7000000>"
    expect Volume '<0.25>'
    expect PlaybackStatus Paused
    xdotool key Escape sleep .3
    xdotool windowfocus "$main" key F1 sleep .4
    # M, Space, 0 and the arrow keys must stay in the focused search field.
    xdotool type --delay 35 'm 0'
    xdotool key Left Up sleep .3
    expect PlaybackStatus Paused
    expect Position "int64 7000000>"
    expect Volume '<0.25>'
    expect Rate '<1.5>'
    xdotool key Escape sleep .3 key m
    expect Volume '<0.0>'
    xdotool key m
    expect Volume '<0.25>'
    xdotool key Right
    expect Position "int64 12000000>"
    xdotool key Left
    expect Position "int64 7000000>"
    xdotool key ctrl+shift+s
    expect Shuffle '<true>'
    xdotool key ctrl+shift+s
    expect Shuffle '<false>'
    # Xvfb maps both the combined key (172) and Play (215) to XF86AudioPlay.
    # Exercise window events directly, observing results via the MPRIS bus.
    xdotool key 215 215
    expect PlaybackStatus Playing
    xdotool key 172
    expect PlaybackStatus Paused
    xdotool key ctrl+p
    mini=$(timeout 5 xdotool search --sync --onlyvisible --name 'Plico Player .* Mini' | head -1)
    xdotool windowfocus "$mini" sleep .3 key 172
    expect PlaybackStatus Playing
    xdotool key 209 209
    expect PlaybackStatus Paused
    xdotool key XF86AudioStop
    expect PlaybackStatus Stopped
    expect Position "int64 0>"
    xdotool key XF86AudioForward
    expect Position "int64 5000000>"
    xdotool key XF86AudioRewind
    expect Position "int64 0>"
    xdotool key Escape sleep .3
    xdotool windowfocus "$main" key 215
    expect PlaybackStatus Playing
    player Pause
    expect PlaybackStatus Paused
    player SetPosition "$path/track/1" 7000000
    expect Position "int64 7000000>"
    echo "Keyboard focus, shortcuts and transport keys passed"
fi
expect MinimumRate "<0.25>"
expect MaximumRate "<4.0>"
# A rate with three decimal places is rounded to hundredths.
for pair in 0.25:0.25 1.749:1.75 4.0:4.0; do
    set_property Rate "<${pair%:*}>"
    expect Rate "<${pair#*:}>"
    expect PlaybackStatus Paused
    expect Position "int64 7000000>"
done
if set_property Rate "<4.1>" 2>/dev/null; then exit 1; fi
expect Rate "<4.0>"
set_property Rate "<1.5>"
set_property Shuffle '<true>'
expect Shuffle '<true>'
set_property Shuffle '<false>'
expect Shuffle '<false>'
set_property LoopStatus "<'Track'>"
expect LoopStatus Track
set_property LoopStatus "<'None'>"
expect LoopStatus None
player Next
expect Metadata "Second clip"
expect Metadata "Plico"
expect Metadata "Examples"
expect CanGoPrevious true
expect CanGoNext false
player Stop
expect PlaybackStatus Stopped
expect Position "int64 0>"
# A late command for the first track must not move the second.
player SetPosition "$path/track/1" 9000000
set_property Volume '<0.5>'
expect Volume '<0.5>'
expect Position "int64 0>"
player Play
player Play
expect PlaybackStatus Playing
player Previous
expect Metadata first.mp4
player PlayPause
expect PlaybackStatus Paused
if [[ ${PLICO_TEST_SHORTCUTS:-} == 1 ]]; then
    xdotool windowfocus "$main" key XF86AudioNext
    expect Metadata "Second clip"
    xdotool key XF86AudioPrev
    expect Metadata first.mp4
fi
call org.mpris.MediaPlayer2.Quit >/dev/null
wait "$pid"
unset pid
grep -Fq 'Seeked (int64 6000000,' "$work/events"
grep -Fq "'PlaybackStatus': <'Stopped'>" "$work/events"
if grep -Eq "'(Volume|Rate)': <1.0>" "$work/events"; then
    echo "Unexpected stale property update" >&2
    exit 1
fi
echo "MPRIS playback controls passed"
if [[ ${PLICO_TEST_REBIND:-} == 1 ]]; then
    # Two separate processes share only this test's isolated preferences.
    for pass in record restart; do
        "${PLICO_TEST_PLAYER:-${CARGO_TARGET_DIR:-target}/debug/plico-player}" "$work/first.mp4" &
        pid=$!
        name=org.mpris.MediaPlayer2.plico_player.instance$pid
        expect PlaybackStatus Playing
        player Pause
        expect PlaybackStatus Paused
        main=$(timeout 4 xdotool search --sync --onlyvisible --pid "$pid" | head -1)
        xdotool windowfocus "$main" windowsize "$main" 390 300 sleep .3
        if [[ "$pass" == record ]]; then
            xdotool key F1 sleep .4 type --delay 40 mute
            sleep .35
            xdotool mousemove --window "$main" 318 175 click 1 sleep .3
            xdotool key f sleep .2 key ctrl+shift+q sleep .3
            xdotool mousemove --window "$main" 325 237 click 1 sleep .35 key Escape sleep .2
        fi
        set_property Volume '<0.5>'
        expect Volume '<0.5>'
        xdotool key m sleep .25
        expect Volume '<0.5>'
        xdotool key ctrl+shift+q
        expect Volume '<0.0>'
        xdotool key ctrl+shift+q
        expect Volume '<0.5>'
        if [[ "$pass" == restart ]]; then
            xdotool key ctrl+p
            mini=$(timeout 5 xdotool search --sync --onlyvisible --name 'Plico Player .* Mini' | head -1)
            xdotool windowfocus "$mini" sleep .25 key ctrl+shift+q
            expect Volume '<0.0>'
            xdotool key Escape sleep .3
            echo "Picture-in-picture shortcut passed"
        fi
        call org.mpris.MediaPlayer2.Quit >/dev/null
        wait "$pid"
        unset pid
    done
    echo "Custom shortcuts survived restart"
fi
