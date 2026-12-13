set -euo pipefail
dest="$PWD/$1"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
tar xf "$3" --strip-components=1 -C "$work"
mkdir "$work/vk"
tar xf "$4" --strip-components=1 -C "$work/vk"
export PKG_CONFIG_PATH="$PWD/$5/lib/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
cd "$work"
flags=(--disable-vulkan)
if [[ $2 == on ]]; then
    flags=(--enable-vulkan --extra-cflags="-Ivk/include")
fi
./configure --prefix=/ --disable-static --enable-shared --disable-debug \
    --disable-autodetect --disable-programs --disable-doc --enable-network --enable-gnutls \
    --enable-avfilter --disable-filters --enable-filter=atempo,abuffer,abuffersink --disable-avdevice --enable-swscale \
    --disable-encoders --disable-muxers --disable-protocols --enable-protocol=file,http,https,tcp,tls,httpproxy,crypto \
    --enable-libdav1d --enable-zlib "${flags[@]}"
make -j"$(nproc --ignore=2)"
make install DESTDIR="$dest"
sed -i 's|^prefix=.*|prefix=${pcfiledir}/../..|' "$dest"/lib/pkgconfig/*.pc
sed -i -e 's|^libdir=.*|libdir=${prefix}/lib|' \
       -e 's|^includedir=.*|includedir=${prefix}/include|' "$dest"/lib/pkgconfig/*.pc
