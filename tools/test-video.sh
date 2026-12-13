#!/usr/bin/env bash
set -euo pipefail
runner=(bazel run //:check --)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export PLICO_TEST_VIDEO="$work/alternating.mp4"
export PLICO_TEST_APP_DATA_ROOT="$work/history"
ffmpeg -hide_banner -loglevel error \
  -f lavfi -i "nullsrc=s=1280x720:r=30,geq=lum='if(mod(N,2),145,81)':cb='if(mod(N,2),54,90)':cr='if(mod(N,2),34,240)'" \
  -frames:v 30 -c:v libx264 -preset fast -pix_fmt yuv420p \
  -colorspace smpte170m -color_range tv "$PLICO_TEST_VIDEO"

# The white frame has a nominal duration of 100 ms but is held from 100 to 700 ms.
export PLICO_TEST_VFR="$work/held.mkv"
ffmpeg -loglevel error -f lavfi \
    -i "nullsrc=s=320x180:r=10:d=1,geq=lum='if(eq(N,1),200,32)':cb=128:cr=128,select='eq(n,0)+eq(n,1)+eq(n,7)+eq(n,9)'" \
    -fps_mode vfr -c:v libx264 -bf 0 -pix_fmt yuv420p "$PLICO_TEST_VFR"
"${runner[@]}" variable_frame_seek -- --ignored --nocapture

export PLICO_TEST_PORTRAIT="$work/portrait.mp4"
ffmpeg -loglevel error -f lavfi \
    -i "color=blue:s=640x360:d=2,drawbox=x=140:y=0:w=180:h=360:c=red:t=fill,drawbox=x=320:y=0:w=180:h=360:c=lime:t=fill" \
    -c:v libx264 -pix_fmt yuv420p "$work/borders.mp4"
ffmpeg -loglevel error -display_rotation:v:0 90 -i "$work/borders.mp4" -c copy "$PLICO_TEST_PORTRAIT"

export PLICO_TEST_PAL="$work/pal.mp4"
ffmpeg -loglevel error -f lavfi -i "testsrc2=s=720x576:r=25:d=1,setsar=64/45" \
    -c:v libx264 -preset ultrafast -pix_fmt yuv420p "$PLICO_TEST_PAL"

for case in online_subtitle_preserves anime4k_paused anamorphic_pal portrait_crop zoom_png software_decode_and_rewind videotoolbox_decode_and_rewind video_tools_loop video_tools_opening_size video_tools_quick_screenshot video_tools_danmaku playlist_advances sleep_timer_playback series_plays_from_middle; do
    "${runner[@]}" "$case" -- --ignored --nocapture
done
if [[ -n "${PLICO_TEST_GPU:-}" ]]; then
    "${runner[@]}" libplacebo_maps -- --ignored --nocapture
fi

export PLICO_TEST_RESTART="$work/restart.mp4"
ffmpeg -loglevel error -f lavfi -i testsrc2=size=320x180:rate=24:duration=12 \
    -c:v libx264 -preset ultrafast -g 24 "$PLICO_TEST_RESTART"
"${runner[@]}" playlist_pause_on_open -- --ignored --nocapture
"${runner[@]}" playlist_clean_restart -- --ignored --nocapture
"${runner[@]}" playlist_one_time_start -- --ignored --nocapture
"${runner[@]}" playlist_external_open -- --ignored --nocapture
"${runner[@]}" playlist_exact_loop -- --ignored --nocapture
"${runner[@]}" playlist_bulk_edit -- --ignored --nocapture
"${runner[@]}" playlist_picture_export -- --ignored --nocapture
"${runner[@]}" local_file_recovery -- --ignored --nocapture
"${runner[@]}" video_side_clicks -- --ignored --nocapture
"${runner[@]}" video_hold_restores_playback_rate -- --ignored --nocapture
"${runner[@]}" playlist_durations_ -- --ignored --nocapture
