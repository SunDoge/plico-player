set -euo pipefail
mkdir -p "$1"
cc "$2" -I"$3/include" -I"$4/include" -I"$5/include" -L"$4/lib" -L"$5/lib" \
    "$3/lib/liblua.a" -lm -ldl -lavcodec -lavutil -lplacebo -o "$1/probe"
