#!/usr/bin/env bash
set -euo pipefail
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export PLICO_TEST_APP_DATA_ROOT="$work/history"
export PLICO_TEST_PGS="$work"
# Generate one Blu-ray display set followed by an explicit clear.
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
segment(7, 0x16, pack('>HHBHBBBB', 640, 360, 0x10, 1, 0, 0, 0, 0))
segment(7, 0x80)
out.close()
PY
ffmpeg -loglevel error -f lavfi -i color=0x283a58:s=640x360:d=10 \
    -c:v libx264 -preset ultrafast -g 25 "$work/sidecar.mp4"
ffmpeg -loglevel error -copyts -i "$work/sidecar.mp4" -i "$work/sidecar.sup" \
    -map 0:v -map 1:s -c copy "$work/embedded.mkv"
pixi run --locked -e tools bazel run //:check -- pgs_subtitles -- --ignored --nocapture
PLICO_TEST_EXPORT="$work" pixi run --locked -e tools bazel run //:check -- export_visible_subtitles -- --ignored --nocapture
