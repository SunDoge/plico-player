#!/usr/bin/env bash
set -euo pipefail
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export PLICO_TEST_APP_DATA_ROOT="$work/history"
export PLICO_TEST_ASS="$work"
cat >"$work/styled.ass" <<'ASS'
[Script Info]
ScriptType: v4.00+
PlayResX: 640
PlayResY: 360
ScaledBorderAndShadow: yes

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,DejaVu Sans,34,&H00FFFFFF,&H000000FF,&H00000000,&H80000000,-1,0,0,0,100,100,0,0,1,2,1,2,12,12,22,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:00.00,0:00:06.00,Default,,0,0,0,,{\an7\pos(24,20)\c&H00FFFF&}North
Dialogue: 1,0:00:01.00,0:00:05.00,Default,,0,0,0,,{\c&HFFFF00&}South
Dialogue: 2,0:00:06.00,0:00:09.00,Default,,0,0,0,,{\move(80,180,560,180)\an5\c&H0000FF&}Moving
ASS
ffmpeg -loglevel error -f lavfi -i color=0x283a58:s=640x360:d=10 \
    -c:v libx264 -preset ultrafast -g 25 "$work/styled.mp4"
ffmpeg -loglevel error -i "$work/styled.mp4" -i "$work/styled.ass" \
    -map 0:v -map 1:s -c copy "$work/embedded.mkv"
{
    sed '/^Dialogue:/,$d' "$work/styled.ass"
    echo 'Dialogue: 0,0:00:00.00,0:00:45.00,Default,,0,0,0,,{\an7\c&H00FFFF&}Sign'
    # Several batches of expired dialogue before the seek target.
    for tick in {100..999}; do
        printf 'Dialogue: 1,0:00:%02d.%02d,0:00:%02d.%02d,Default,,0,0,0,,Fast\n' "$((tick/100))" "$((tick%100))" "$(((tick+1)/100))" "$(((tick+1)%100))"
    done
    for second in {10..40}; do
        printf 'Dialogue: 1,0:00:%02d.00,0:00:%02d.50,Default,,0,0,0,,{\\c&HFFFF00&}Dialogue\n' "$second" "$second"
    done
} >"$work/sign.ass"
ffmpeg -loglevel error -stream_loop 4 -i "$work/styled.mp4" -c copy "$work/sign.mp4"
ffmpeg -loglevel error -i "$work/sign.mp4" -i "$work/sign.ass" \
    -map 0:v -map 1:s -max_interleave_delta 0 -c copy "$work/signs.mkv"
if [[ $(uname -s) == Linux ]] && command -v fc-match >/dev/null; then
    mkdir -p "$work/local/Fonts"
    cp "$work/styled.ass" "$work/attached.ass"
    cp "$(fc-match -f '%{file}' 'DejaVu Sans')" "$work/local/Fonts/sidecar.ttf"
    ffmpeg -loglevel error -i "$work/embedded.mkv" -map 0 -c copy \
        -attach "$work/local/Fonts/sidecar.ttf" -metadata:s:t:0 mimetype=application/x-truetype-font "$work/attached.mkv"
    printf '<fontconfig></fontconfig>\n' >"$work/empty.conf"
    FONTCONFIG_FILE="$work/empty.conf" bazel run //:check -- isolated_movie_fonts -- --ignored
fi
bazel run //:check -- styled_subtitles -- --ignored --nocapture
cp "$work/styled.mp4" "$work/plain.mp4"
printf '1\n00:00:01,000 --> 00:00:04,000\nA plain caption\nLine two\n' >"$work/plain.srt"
PLICO_TEST_EXPORT="$work" bazel run //:check -- export_visible_subtitles -- --ignored --nocapture
ffmpeg -loglevel error -i "$work/plain.mp4" -i "$work/plain.srt" \
    -map 0:v -map 1:s -c copy "$work/dual.mkv"
printf '1\n00:00:01,500 --> 00:00:06,000\nTranslation\n' >"$work/translation.srt"
bazel run //:check -- dual_subtitles -- --ignored --nocapture
cat >"$work/long.srt" <<'SRT'
1
00:00:01,000 --> 00:00:45,000
Sign

2
00:00:04,000 --> 00:00:41,000
Second

3
00:00:30,000 --> 00:00:31,000
Speech
SRT
ffmpeg -loglevel error -i "$work/sign.mp4" -i "$work/long.srt" \
    -map 0:v -map 1:s -max_interleave_delta 0 -c copy "$work/long.mkv"
bazel run //:check -- embedded_text_seeks -- --ignored --nocapture
