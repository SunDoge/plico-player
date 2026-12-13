#!/usr/bin/env bash
# Generate a small, redistributable fixture without checking in media.
set -euo pipefail
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cat > "$work/cues.srt" <<'SRT'
1
00:00:01,000 --> 00:00:04,000
First line, test
字幕测试

2
00:00:05,000 --> 00:00:10,000
Second chapter
SRT
cat > "$work/chapters" <<'META'
;FFMETADATA1
[CHAPTER]
TIMEBASE=1/1000
START=0
END=5000
title=Intro
[CHAPTER]
TIMEBASE=1/1000
START=5000
END=16000
title=Main
META
export PLICO_TEST_TRACKS="$work/tracks.mkv"
ffmpeg -loglevel error -f lavfi -i testsrc2=s=320x180:r=24:d=16 \
    -f lavfi -i sine=frequency=440:duration=16 -f lavfi -i sine=frequency=880:duration=16 \
    -i "$work/cues.srt" -i "$work/chapters" -map 0:v -map 1:a -map 2:a -map 3:s -map_chapters 4 \
    -metadata:s:a:0 language=eng -metadata:s:a:1 language=jpn -metadata:s:s:0 language=zho \
    -c:v libx264 -preset ultrafast -g 24 -c:a pcm_s16le -c:s srt "$PLICO_TEST_TRACKS"
pixi run --locked -e tools bazel run //:check -- media_tracks -- --ignored --nocapture
ffmpeg -loglevel error -i "$PLICO_TEST_TRACKS" -map 0:v -map 0:s -c copy "$work/silent.mkv"
ffmpeg -loglevel error -i "$work/silent.mkv" -i "$work/cues.srt" \
    -map 0:v -map 0:s -map 1:s -c copy -metadata:s:s:0 language=zho -metadata:s:s:1 language=zho \
    -disposition:s:0 default+forced -disposition:s:1 0 "$work/forced.mkv"
cp "$work/silent.mkv" "$work/Show.01.mkv"
touch "$work/Show.01.srt"
sed 's/First line, test/English/' "$work/cues.srt" > "$work/Show.01.en.srt"
sed 's/First line, test/Chinese/' "$work/cues.srt" > "$work/Show.01.zh-Hans.SRT"
cp "$work/cues.srt" "$work/Show.010.srt"
# The sync test deliberately corrupts Show.01's preferred sidecar.
for ext in mkv en.srt zh-Hans.SRT; do
    cp "$work/Show.01.$ext" "$work/Bilingual.$ext"
done
pixi run --locked -e tools bazel run //:check -- mixed_sidecar_batch -- --ignored --nocapture
pixi run --locked -e tools bazel run //:check -- paused_subtitle_sync -- --ignored --nocapture
pixi run --locked -e tools bazel run //:check -- paused_bookmark_shortcuts -- --ignored --nocapture
ffmpeg -loglevel error -f lavfi -i "color=red:s=640x360:d=1[a];color=blue:s=640x360:d=1[b];[a][b]concat=n=2:v=1:a=0" \
    -c:v libx264 -preset ultrafast "$work/red-blue.mkv"
ffmpeg -loglevel error -f lavfi -i color=lime:s=640x360:d=2 \
    -c:v libx264 -preset ultrafast "$work/green.mkv"
pixi run --locked -e tools bazel run //:check -- thumbnail_latest_request -- --ignored --nocapture
pixi run --locked -e tools bazel run //:check -- subtitle_navigation_real_files -- --ignored --nocapture
