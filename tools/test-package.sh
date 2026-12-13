#!/usr/bin/env bash
# Verify the extracted archive without the checkout, Cargo cache or Pixi environment.
set -euo pipefail
if [[ ${1:-} != --session ]]; then
    archive=$(realpath "${1:?Usage: tools/test-package.sh ARCHIVE [SCREENSHOT]}")
    (cd "$(dirname "$archive")" && sha256sum -c "$(basename "$archive").sha256")
    work=$(mktemp -d /tmp/plico-package.XXXXXXXX)
    trap 'rm -rf "$work"' EXIT
    mkdir -m 700 "$work/moved 播放器 80% & clip"
    cp "$0" "$(dirname "$0")/test-session.conf" "$work/"
    tar -xJf "$archive" -C "$work/moved 播放器 80% & clip" --strip-components=1
    ffmpeg -loglevel error -f lavfi -i color=0x283a58:s=640x360:d=30 \
        -c:v libx264 -preset ultrafast -g 25 "$work/clip.mp4"
    printf '1\n00:00:00,000 --> 00:00:29,000\nPortable playback\n' >"$work/clip.srt"
    timeout 35 bwrap --die-with-parent --ro-bind / / --dev-bind /dev /dev \
        --tmpfs /tmp --bind "$work" "$work" --tmpfs /home --chdir "$work" \
        --perms 0700 --dir /home/player --perms 0700 --dir /tmp/runtime -- \
        env -i LANG=C.UTF-8 PATH=/usr/bin:/bin HOME=/home/player XDG_RUNTIME_DIR=/tmp/runtime \
        XDG_SESSION_TYPE=x11 PLICO_TEST_APP_DATA_ROOT=/tmp/data \
        xvfb-run -a dbus-run-session --config-file="$work/test-session.conf" -- \
        bash test-package.sh --session
    if [[ -n ${2:-} ]]; then cp "$work/player.png" "$2"; fi
    exit 0
fi

exe="$PWD/moved 播放器 80% & clip/bin/plico-player"
"$exe" --help >/dev/null
"$exe" "$PWD/clip.mp4" &
pid=$!
trap 'kill "$pid" 2>/dev/null || true' EXIT
call() {
    gdbus call --session --dest "org.mpris.MediaPlayer2.plico_player.instance$pid" \
        --object-path /org/mpris/MediaPlayer2 --method "$@"
}
for _ in {1..200}; do
    kill -0 "$pid"
    position=$(call org.freedesktop.DBus.Properties.Get org.mpris.MediaPlayer2.Player Position 2>/dev/null || true)
    if [[ $position =~ int64\ ([0-9]+) ]] && (( BASH_REMATCH[1] > 1000000 )); then
        call org.mpris.MediaPlayer2.Player.Pause
        window=$(xdotool search --onlyvisible --pid "$pid" | head -1)
        import -window "$window" player.png
        # Sample the video centre away from subtitles and floating controls.
        convert player.png -gravity center -crop 1x1+0+0 +repage \
            -format '%[fx:abs(r*255-40)+abs(g*255-58)+abs(b*255-88)]' info: |
            awk '{print "RGB error:", $1; exit ($1 >= 15)}'
        call org.mpris.MediaPlayer2.Quit
        wait "$pid"
        trap - EXIT
        echo "Relocated playback passed at $position"
        break
    fi
    sleep .05
done
if [[ ! -s player.png ]]; then
    echo "Playback stalled at $position" >&2
    exit 1
fi

bundle="$PWD/moved 播放器 80% & clip"
export XDG_DATA_HOME="$HOME/桌面 data"
launcher="$XDG_DATA_HOME/applications/plico-player.desktop"
mkdir -p "$(dirname "$launcher")" "$HOME/.config"
cat >"$(dirname "$launcher")/existing.desktop" <<'ENTRY'
[Desktop Entry]
Name=Existing player
Type=Application
Exec=/bin/true %F
MimeType=video/mp4;
ENTRY
printf '[Default Applications]\nvideo/mp4=existing.desktop;\n' > "$HOME/.config/mimeapps.list"
cp "$HOME/.config/mimeapps.list" before.list
python3 "$bundle/desktop.py" install
desktop-file-validate "$launcher"
gio mime video/mp4 | grep -F plico-player.desktop
gio mime video/mp4 | grep -F 'Default application' | grep -F 'existing.desktop'
cmp before.list "$HOME/.config/mimeapps.list"
cp clip.mp4 "第一 部.mp4"
cp clip.mp4 "Second & 50%.mp4"
gio launch "$launcher" "$PWD/第一 部.mp4" "$PWD/Second & 50%.mp4"
window=$(timeout 6 xdotool search --sync --onlyvisible --class '^plico-player$' | head -1)
pid=$(xdotool getwindowpid "$window")
trap 'kill "$pid" 2>/dev/null || true' EXIT
expect_track() {
    local actual
    for _ in {1..100}; do
        actual=$(call org.freedesktop.DBus.Properties.Get org.mpris.MediaPlayer2.Player Metadata 2>/dev/null || true)
        if [[ "$actual" == *"$1"* ]]; then return; fi
        sleep .05
    done
    echo "Expected $1, got $actual" >&2
    exit 1
}
expect_track "第一 部.mp4"
call org.freedesktop.DBus.Properties.Get org.mpris.MediaPlayer2 DesktopEntry | grep -F "'plico-player'"
call org.mpris.MediaPlayer2.Player.Next
expect_track "Second & 50%.mp4"

# Reuse the original PID even when the first player is paused. Relative
# arguments must be resolved by the sending process in its own directory.
call org.mpris.MediaPlayer2.Player.Pause
mkdir extras
cp clip.mp4 extras/replacement.mp4
cp clip.mp4 extras/appended.mp4
gio launch "$launcher" "$PWD/extras/replacement.mp4"
expect_track replacement.mp4
call org.mpris.MediaPlayer2.Player.Pause
(cd extras && timeout 5 "$exe" --enqueue appended.mp4)
expect_track replacement.mp4
call org.freedesktop.DBus.Properties.Get org.mpris.MediaPlayer2.Player PlaybackStatus | grep -F Paused
for _ in {1..80}; do
    can_next=$(call org.freedesktop.DBus.Properties.Get org.mpris.MediaPlayer2.Player CanGoNext)
    if [[ $can_next == *true* ]]; then break; fi
    sleep .05
done
[[ $can_next == *true* ]]
call org.mpris.MediaPlayer2.Player.Next
expect_track appended.mp4
[[ $(xdotool search --onlyvisible --class '^plico-player$') == "$window" ]]
echo "Desktop window reuse and paused enqueue passed"
call org.mpris.MediaPlayer2.Quit
trap - EXIT
python3 "$bundle/desktop.py" remove
[[ ! -e $launcher ]]
cmp before.list "$HOME/.config/mimeapps.list"
cp "$(dirname "$launcher")/existing.desktop" "$launcher"
for action in install remove; do
    if python3 "$bundle/desktop.py" "$action" 2>/dev/null; then
        echo "Expected refusal to change unrelated launcher" >&2
        exit 1
    fi
done
cmp "$(dirname "$launcher")/existing.desktop" "$launcher"
echo "Desktop registration, multiple files and removal passed"
