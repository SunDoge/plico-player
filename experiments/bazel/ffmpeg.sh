set -euo pipefail
dest="$PWD/$1"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
tar xf "$3" --strip-components=1 -C "$work"
mkdir "$work/vk"
tar xf "$4" --strip-components=1 -C "$work/vk"
cd "$work"
flags=(--disable-vulkan)
if [[ $2 == on ]]; then
    flags=(--enable-vulkan --enable-hwaccel=h264_vulkan --extra-cflags="-Ivk/include")
fi
./configure --prefix=/ --disable-static --enable-shared --disable-debug \
    --disable-autodetect --disable-programs --disable-doc --disable-network \
    --disable-avfilter --disable-avdevice --disable-swscale --disable-everything \
    --enable-protocol=file --enable-demuxer=mov,wav --enable-parser=h264,aac \
    --enable-decoder=h264,aac,pcm_s16le "${flags[@]}"
make -j16
make install DESTDIR="$dest"
sed -i 's|^prefix=.*|prefix=${pcfiledir}/../..|' "$dest"/lib/pkgconfig/*.pc
sed -i -e 's|^libdir=.*|libdir=${prefix}/lib|' \
       -e 's|^includedir=.*|includedir=${prefix}/include|' "$dest"/lib/pkgconfig/*.pc
