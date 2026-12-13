set -euo pipefail
dest="$PWD/$1"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
tar xf "$2" --strip-components=1 -C "$work"
cd "$work"
export CC=cc CCACHE_DISABLE=1
meson setup build --prefix=/ --libdir=lib --buildtype=release \
    --default-library=static -Db_staticpic=true -Denable_tests=false \
    -Denable_tools=false -Denable_docs=false
meson install -C build --destdir "$dest"
sed -i 's|^prefix=.*|prefix=${pcfiledir}/../..|;s|^libdir=.*|libdir=${prefix}/lib|;s|^includedir=.*|includedir=${prefix}/include|' "$dest"/lib/pkgconfig/dav1d.pc
