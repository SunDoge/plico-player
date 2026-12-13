set -euo pipefail
dest="$PWD/$1"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
tar xf "$2" --strip-components=1 -C "$work"
cd "$work"
make -j4 linux
make install INSTALL_TOP="$dest"
