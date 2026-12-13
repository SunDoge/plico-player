set -euo pipefail
source "$6" "$7" "$1"
tar xf "$2" --strip-components=1 -C "$work"
tar xf "$3" --strip-components=1 -C "$work/3rdparty/Vulkan-Headers"
tar xf "$4" --strip-components=1 -C "$work/3rdparty/fast_float"
export PKG_CONFIG_PATH="$PWD/$5/lib/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
cd "$work"

meson setup build --prefix=/ --libdir=lib --buildtype=release --wrap-mode=nodownload \
    -Dvulkan=enabled -Dvk-proc-addr=enabled -Dshaderc=enabled -Dglslang=disabled -Dopengl=disabled \
    -Ddemos=false -Dtests=false -Dlibdovi=disabled
DESTDIR="$dest" ninja -C build -j8 install
cp -R 3rdparty/Vulkan-Headers/include/. "$dest/include/"
relocate_pc
