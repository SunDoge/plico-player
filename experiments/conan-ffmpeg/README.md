# Conan 2 FFmpeg experiment

Linux x86-64 only. This is a runtime substitution test for the existing
player, not a release package. Build the normal SDK with `bazel build //:media` first.
The recipe uses the host GCC, make, pkg-config and Vulkan development
headers. Conan manages NASM and the FFmpeg cache. Set FF_SOURCE to an
absolute path to ffmpeg-7.1.5.tar.xz to reuse a verified download.

From the player root, with Conan 2 on PATH and the red/green fixture from
the top-level README:

```sh
export CONAN_HOME="$PWD/target/conan-home"
conan profile detect --exist-ok
conan create experiments/conan-ffmpeg --build=missing -o 'player-ffmpeg/*:vulkan=True'
conan install --requires=player-ffmpeg/7.1.5 --build=never -nr \
    -o 'player-ffmpeg/*:vulkan=True' --deployer=runtime_deploy -of=target/conan-vk
export PLICO_TEST_VIDEO=/tmp/plico-player-test.mp4
LD_LIBRARY_PATH="$PWD/target/conan-vk:$PWD/bazel-bin/third_party/media/placebo-sdk/lib:$PWD/bazel-bin/third_party/media/ass-sdk/lib:$PWD/bazel-bin/third_party/media/shaderc-sdk/lib" \
    ANV_VIDEO_DECODE=1 PLICO_TEST_GPU=Intel cargo test --locked libplacebo_maps -- --ignored
```

Repeat both Conan commands with vulkan=False and a different output
directory to test the second package ID. Use software_decode_and_rewind
in place of libplacebo_maps for that build.

Only local MOV/MP4 and WAV input with H.264, AAC and PCM S16LE decoders
is enabled. The cache does not track changes to system Vulkan headers.
The deployed libraries do not include libplacebo or its dependencies.
