# Plico Player

A desktop player for local video files. FFmpeg demuxes and decodes video and
audio through local bindings. Plico displays frames rendered by libplacebo.
CPAL sends stereo samples to the default output device. Playback follows
the audio callback's predicted presentation time while audio is available.
The worker resamples to the device rate and keeps up to 1/6 second queued.
Muting consumes samples without seeking or restarting the decoder.

## Run

Install Pixi, Rust, a C compiler, pkg-config and the Plico desktop build
dependencies. Linux also needs ALSA development headers and a Vulkan driver.
Pixi supplies libplacebo 7.387 and Vulkan headers. Commit `pixi.lock` with
dependency changes.

On Linux the default environment uses system FFmpeg 7.1 for Vulkan Video.
Install the development packages for `libavformat`, `libavcodec`, `libavutil`
and `libswresample`. Check that `ffmpeg -hwaccels` lists `vulkan` for hardware
playback. On macOS the default environment includes FFmpeg from conda-forge.

```sh
pixi install --locked
pixi run play
pixi run play "/path/to/video.mp4"
pixi run test
```

For development without system FFmpeg, use `pixi run -e bundled play "/path/to/video.mp4"`.
This environment includes conda-forge FFmpeg 7.1.1. Its Linux build lacks
Vulkan Video, so the player decodes on the CPU and renders via libplacebo.
Both environments set pkg-config search paths and embed the local environment
library directory in the development binary's runtime search path. Rebuild
after moving the checkout. This does not produce a portable release bundle.

The lock covers Linux and macOS on x86-64 and ARM64. Playback has been tested
on Linux x86-64 only. The Plico Git revision may require the local checkout
described below.

Use **Open…**, or drop a local file on the window. Playback starts when the
file is ready. The timeline seeks on release while dragging. At the end of
a video, **Play** starts it again from the beginning.

| Key | Action |
| --- | --- |
| Ctrl+O (Cmd+O on macOS) | Open a file |
| Space | Play / pause |
| Left / Right | Seek five seconds |
| M | Mute / unmute |

When the timeline has keyboard focus, its arrow keys adjust the slider
directly.

## Vulkan hardware playback

On Linux, the player opens a Vulkan device with an H.264 decode queue when
the window adapter exposes it. FFmpeg, libplacebo and wgpu share that device.
FFmpeg's Vulkan planes are mapped in place. libplacebo converts the frame into
a wgpu texture, and Plico draws that texture into the window. Timeline
semaphores synchronize both handoffs. Other codecs and incompatible adapters
use the software decoder and RGBA upload path.

Some Intel Mesa versions need `ANV_VIDEO_DECODE=1` to expose Vulkan Video.
The startup log identifies the adapter and prints `FFmpeg Vulkan decode →
libplacebo → wgpu shared texture` when the first frame uses this path.

The hardware regression test needs a 30-frame red/green H.264 clip.
Generate it with the FFmpeg CLI and run the test:

```sh
ffmpeg -hide_banner -loglevel error \
  -f lavfi -i "nullsrc=s=1280x720:r=30,geq=lum='if(mod(N,2),145,81)':cb='if(mod(N,2),54,90)':cr='if(mod(N,2),34,240)'" \
  -frames:v 30 -c:v libx264 -preset fast -pix_fmt yuv420p \
  -colorspace smpte170m -color_range tv -y /tmp/plico-player-test.mp4

ANV_VIDEO_DECODE=1 PLICO_TEST_GPU=Intel PLICO_TEST_VIDEO=/tmp/plico-player-test.mp4 \
  pixi run --locked cargo test --locked libplacebo_maps_hardware_frames_into_the_actual_plico_scene \
  -- --ignored --nocapture
```

The test checks the displayed output pixels, seek-back and that Plico's
image upload count stays unchanged.

The same fixture can exercise the software decoder. The CPAL test uses a
separate clip containing at least four seconds of audio and plays sound.

```sh
PLICO_TEST_VIDEO=/tmp/plico-player-test.mp4 pixi run --locked cargo test --locked software_decode_and_rewind -- --ignored
PLICO_TEST_AUDIO=/path/to/audio.wav pixi run --locked cargo test --locked cpal_play_pause_seek -- --ignored
```

## Updating the FFmpeg and libplacebo bindings

Normal builds use the checked-in `src/placebo/sys.rs` and `src/ffmpeg/sys.rs`. Only regeneration
requires libclang and rustfmt. The generator has a separate Cargo lockfile
and reads the headers selected by pkg-config. The native build rejects a
different `PL_API_VER` or FFmpeg library ABI major. The current FFmpeg library
majors are avformat 61, avcodec 61, avutil 59 and swresample 5.

When upgrading either library, update the dependency and lockfile and regenerate on Linux
x86-64 with the matching development headers. Review and commit the diff
after running the hardware test above.

```sh
pixi run --locked bindings
pixi run --locked cargo test --locked
```

## Plico development revisions

The lockfile pins Plico to a Git revision. If that revision is still local,
use a Git URL rewrite for an individual Cargo command. The local Plico clone
must contain the exact pinned commit.

```sh
plico_checkout="$(cd ../plico && pwd)"
env CARGO_NET_GIT_FETCH_WITH_CLI=true GIT_CONFIG_COUNT=1 \
  GIT_CONFIG_KEY_0="url.file://$plico_checkout/.insteadOf" \
  GIT_CONFIG_VALUE_0=https://github.com/SunDoge/plico.git \
  pixi run --locked play "/path/to/video.mp4"
```

## License

Plico Player is licensed under GPL-3.0-or-later. Plico and the native
libraries retain their own licenses. The repository ships source and uses
the installed FFmpeg and libplacebo libraries.
