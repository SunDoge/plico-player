#!/usr/bin/env bash
set -euo pipefail
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export PLICO_TEST_APP_DATA_ROOT="$work/history"
export PLICO_TEST_PGS="$work"
# A display and clear separated by more than the normal seek preroll.
python3 - "$work/sidecar.sup" <<'PY'
from struct import pack
import sys

out = open(sys.argv[1], 'wb')
def segment(t, kind, payload=b''):
    out.write(b'PG' + pack('>IIBH', t * 90000, 0, kind, len(payload)) + payload)

rows = [
    "11110 01111 02222",
    "10001 10000 20000",
    "10001 10000 20000",
    "11110 10111 02220",
    "10000 10001 00002",
    "10000 10001 00002",
    "10000 01111 22220",
]
w, h = len(rows[0]) * 6, len(rows) * 6
x, y = (640 - w) // 2, 268
rle = b''.join((b''.join(bytes([int(c) or 3]) * 6 for c in row.replace(' ', '0')) + b'\0\0') * 6 for row in rows)
segment(1, 0x16, pack('>HHBHBBBBHBBHH', 640, 360, 0x10, 0, 0x80, 0, 0, 1, 0, 0, 0, x, y))
segment(1, 0x17, pack('>BBHHHH', 1, 0, x, y, w, h))
segment(1, 0x14, bytes([0, 0, 1, 235, 128, 128, 255, 2, 81, 240, 90, 128, 3, 16, 128, 128, 0]))
segment(1, 0x15, pack('>HBB', 0, 0, 0xc0) + (len(rle)+4).to_bytes(3, 'big') + pack('>HH', w, h) + rle)
segment(1, 0x80)
segment(37, 0x16, pack('>HHBHBBBB', 640, 360, 0x10, 1, 0, 0, 0, 0))
segment(37, 0x80)
out.close()
PY
ffmpeg -loglevel error -f lavfi -i color=0x283a58:s=640x360:d=50 \
    -c:v libx264 -preset ultrafast -g 25 "$work/sidecar.mp4"
ffmpeg -loglevel error -copyts -i "$work/sidecar.mp4" -i "$work/sidecar.sup" \
    -map 0:v -map 1:s -max_interleave_delta 0 -c copy "$work/embedded.mkv"
# Convert the same image into a timed DVD SPU. Unlike PGS this packet
# must disappear without a separate clear, including after a backward seek.
ffmpeg -loglevel error -copyts -i "$work/sidecar.mp4" -fix_sub_duration -i "$work/sidecar.sup" \
    -map 0:v -map 1:s -c:v copy -c:s dvdsub "$work/dvd.mkv"
cp "$work/sidecar.mp4" "$work/external.mp4"
ffmpeg -loglevel error -i "$work/dvd.mkv" -map 0:s -c copy -f vob "$work/external.sub"
cat >"$work/external.idx" <<'IDX'
# VobSub index file, v7 (do not modify this line!)
size: 640x360
palette: 000000, 0000ff, 00ff00, ff0000, ffff00, ff00ff, 00ffff, ffffff, 808000, 8080ff, 800080, 80ff80, 008080, ff8080, 555555, aaaaaa
id: en, index: 0
timestamp: 00:00:01:000, filepos: 000000000
IDX
# Two private streams in one file, with distinct cue timelines.
cp "$work/sidecar.mp4" "$work/bilingual.mp4"
cp "$work/sidecar.mp4" "$work/manual.mp4"
python3 - "$work" <<'PY'
from pathlib import Path
import sys

root = Path(sys.argv[1])
first = (root / "external.sub").read_bytes()
second = bytearray(first)
packet = first.index(b"\x00\x00\x01\xbd")
stream = packet + 9 + first[packet + 8]
assert first[stream] == 0x20
second[stream] = 0x21
(root / "bilingual.sub").write_bytes(first + second)
(root / "bilingual.idx").write_text(
    (root / "external.idx").read_text()
    + f"id: zh, index: 1\ntimestamp: 00:00:06:000, filepos: {len(first):09x}\n"
)
PY
# Offset a second track so that only one composition is visible at 39s.
ffmpeg -loglevel error -copyts -i "$work/sidecar.mp4" -i "$work/sidecar.sup" \
    -itsoffset 5 -i "$work/sidecar.sup" -map 0:v -map 1:s -map 2:s \
    -max_interleave_delta 0 -c copy "$work/languages.mkv"
bazel run //:check -- pgs_subtitles -- --ignored --nocapture
PLICO_TEST_EXPORT="$work" bazel run //:check -- export_visible_subtitles -- --ignored --nocapture
