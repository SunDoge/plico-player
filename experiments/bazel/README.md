# Bazel native media experiment

This standalone Linux x86-64 workspace builds FFmpeg 7.1.5, libplacebo
7.387.0 and Lua 5.4.8. Cargo still owns the Rust application. The Lua
probe is separate from the player and only runs a trusted local script.

Use Bazel 9.3.3, GCC/G++, make, NASM, tar/xz, pkg-config, Meson, Python
with Jinja2, Ninja, Vulkan and shaderc development packages. The normal
Plico desktop dependencies and a Vulkan driver are also needed for the
player. Start with a clean library path to avoid mixing native libraries. If a tool
or SDK lives under /tmp, make it visible to the Bazel sandbox or move it
to a normal install prefix.

Run from this directory:

```sh
cache="$HOME/.cache/plico-player/bazel"
bazel build --disk_cache="$cache" //:smoke
cat bazel-bin/result.txt
./with-sdk.sh cargo run --locked -- /path/to/clip.mp4
```

The smoke target builds a C executable linked to Lua, FFmpeg and
libplacebo. Change config.lua from h264 to aac and rebuild to run just
the probe. The optional Lua target is absent from the media-only build:

```sh
bazel build --disk_cache="$cache" --define=vulkan=off //:media
bazel build --disk_cache="$cache" //:media
```

The switch controls FFmpeg H.264 hardware decoding. libplacebo always
uses Vulkan. The FFmpeg configuration intentionally matches the Conan
probe and supports local MOV/MP4 and WAV with H.264, AAC and PCM S16LE.
The wrapper runs commands from the player root and prepends both SDK
directories to pkg-config and runtime library paths. To run the hardware
test with the alternating clip from the player README:

```sh
ANV_VIDEO_DECODE=1 PLICO_TEST_GPU=Intel PLICO_TEST_VIDEO=/tmp/plico-player-test.mp4 \
  ./with-sdk.sh cargo test --locked libplacebo_maps -- --ignored --nocapture
```

Each library is one sandboxed action. Bazel tracks pinned source archives,
scripts and action environment values. Host tools, shaderc and system
headers are not fully declared inputs. Use a fresh cache after changing
them. Do not share this cache across different toolchains. No remote
cache, cross-platform distribution or runtime scripting API is configured.
