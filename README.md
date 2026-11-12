# Plico Player

A small open-source desktop media player built with [Plico](https://github.com/SunDoge/plico) and libmpv.

The first version intentionally stays small: local files and URLs, open-file dialog, play/pause,
seeking, volume/mute, fullscreen, loading/error states, and keyboard controls.

## Requirements

Install libmpv and its development files before building:

- Debian/Ubuntu: `sudo apt install libmpv-dev`
- Fedora: `sudo dnf install mpv-libs-devel`
- macOS with Homebrew: `brew install mpv`

Then run:

```sh
cargo run --release -- /path/to/video.mp4
# or
cargo run --release -- https://example.test/video.mp4
```

The app selects wgpu's GL backend automatically because that is the backend
shared with libmpv. An explicit `WGPU_BACKEND` environment value is respected.

Keyboard controls:

- `Space`: play/pause
- `Left` / `Right`: seek 5 seconds
- `M`: mute/unmute
- `F`: fullscreen
- `Ctrl+O` / `Command+O`: open media

## Architecture and current limits

The app owns libmpv through Plico's `plico-video` surface. Plico provides the immediate UI,
window host, and wgpu renderer. This repository does not bundle libmpv or FFmpeg binaries.

On Linux the player uses libmpv's OpenGL render API with a texture owned by Plico's wgpu
renderer. Video frames stay on the GPU on the normal path. The status bar reports mpv's active
hardware decoder (`vaapi`, `vaapi-copy`, and so on) when one is available. HDR, playlists, and
native packaging remain future work.

## License

Plico Player is licensed under GPL-3.0-or-later. mpv is GPLv2+ by default and can only be built
as LGPLv2.1+ under its documented restricted configuration; linked dependencies such as FFmpeg
can change the effective license again. Distributors must audit the exact libmpv/FFmpeg build they
ship and provide the corresponding notices and source as required.

Plico remains separately licensed under its own license. The app pins its Plico Git revision so
building it does not depend on an adjacent framework checkout.
