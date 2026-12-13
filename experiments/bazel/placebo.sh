set -euo pipefail
dest="$PWD/$1"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
tar xf "$2" --strip-components=1 -C "$work"
tar xf "$3" --strip-components=1 -C "$work/3rdparty/Vulkan-Headers"
tar xf "$4" --strip-components=1 -C "$work/3rdparty/fast_float"
cd "$work"
export CC=cc CXX=c++ CCACHE_DISABLE=1
meson setup build --prefix=/ --libdir=lib --buildtype=release --wrap-mode=nodownload \
    -Dvulkan=enabled -Dshaderc=enabled -Dglslang=disabled -Dopengl=disabled \
    -Ddemos=false -Dtests=false -Dlibdovi=disabled
DESTDIR="$dest" ninja -C build -j8 install
sed -i 's|^prefix=.*|prefix=${pcfiledir}/../..|' "$dest"/lib/pkgconfig/*.pc
