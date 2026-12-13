set -euo pipefail
source "$6" "$7" "$1"
tar xf "$3" --strip-components=1 -C "$work"
mkdir "$work/vk"
tar xf "$4" --strip-components=1 -C "$work/vk"
export PKG_CONFIG_PATH="$PWD/$5/lib/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
cd "$work"
flags=(--disable-vulkan)
tls=(--enable-openssl)
if [[ $(uname) == Darwin ]]; then
    flags+=(--enable-videotoolbox)
    tls=(--enable-securetransport --install-name-dir=@rpath)
elif [[ $2 == on ]]; then
    flags=(--enable-vulkan --extra-cflags="-Ivk/include")
fi
./configure --prefix=/ --disable-static --enable-shared --disable-debug \
    --disable-autodetect --disable-programs --disable-doc --enable-network "${tls[@]}" \
    --enable-avfilter --disable-filters --enable-filter=atempo,abuffer,abuffersink --disable-avdevice --enable-swscale \
    --disable-encoders --disable-muxers --disable-protocols --enable-protocol=file,http,https,tcp,tls,httpproxy,crypto \
    --enable-libdav1d --enable-zlib "${flags[@]}"
if [[ $(uname) == Darwin ]]; then
    for codec in H264 HEVC; do
        grep -qx "#define CONFIG_${codec}_VIDEOTOOLBOX_HWACCEL 1" config_components.h || {
            echo "FFmpeg was configured without $codec VideoToolbox decoding" >&2
            exit 1
        }
    done
fi
make -j8
make install DESTDIR="$dest"
relocate_pc
