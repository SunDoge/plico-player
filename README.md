# Plico Player

A desktop player for local media and HTTP(S) streams. FFmpeg demuxes and decodes video and
audio through local bindings. Plico displays frames rendered by libplacebo.
CPAL sends stereo samples to the selected output device. Playback follows
the audio callback's predicted presentation time while audio is available.
The worker resamples to the device rate and keeps up to 1/6 second queued.
Muting consumes samples without seeking or restarting the decoder.

## Build with Bazel

Install Bazelisk as `bazel`, stable Rust, a C/C++ toolchain, Python 3.11+,
make, pkg-config, unzip, tar, xz and zstd. On Linux install development
packages for Vulkan, OpenSSL, zlib, FreeType, FriBidi, HarfBuzz, libunibreak,
Fontconfig and the Plico desktop dependencies (ALSA, Pango, Wayland and X11).
See the CI workflow for the Ubuntu package list. Use a Vulkan driver for playback.
For macOS see the platform setup below. Run from the repository root.

```sh
bazel build //:media
bazel run //:player -- "/path/to/video.mp4"
bazel run //:check
```

The first command is optional. Both launchers depend on the native SDK.
Bazel builds FFmpeg 7.1.5 with a restricted protocol and filter list, static
dav1d 1.5.1 for AV1, Vulkan-only libplacebo 7.387 and shared libass 0.17.4
with Fontconfig on Linux or Core Text on macOS. FFmpeg uses OpenSSL on
Linux and Secure Transport on macOS. To disable Linux Vulkan decoding
while keeping GPU rendering use `bazel run --define=vulkan=off //:player -- FILE`.

Bazel downloads checksum-pinned Ninja and patchelf release binaries, the
Meson and Jinja Python sources and conda-forge binary archives for NASM
(x86 only), shaderc, glslang and SPIRV-Tools. No environment activation
or dependency solver is required. Bazel caches each native target separately.
CI also persists the repository downloads, action cache and Cargo dependencies.
The host still supplies the compiler, platform SDKs and system libraries.
After changing a system toolchain or system library in place, use
`bazel clean` to invalidate native outputs.

## Build with Anvix on Linux

Anvix can build the player alongside Bazel on x86_64 or aarch64. Install the
Linux host dependencies listed above, Bun and curl. Use an Anvix build with
Cargo environment expansion, `genrule.publish`, `command_run` and `__host`.
From this repository, you can install a local copy of the CLI and its
TypeScript compiler once.

```sh
mkdir -p .anvix
/path/to/anvix/anvix bundle .anvix/bin
export PATH="$PWD/.anvix/bin:$PATH"
```

Run the following commands from the player repository root:

```sh
anvix check                          # strict TypeScript and target checks
anvix build :media                   # optional, built automatically below
anvix build --debug :player
anvix build --debug --cargo-native --daemon :player  # mutable Cargo output
anvix daemon stop                    # optional, stops the workspace worker
anvix run --debug :player -- "/path/to/video.mp4"
anvix test --debug :check
anvix run :cargo -- test --locked --workspace
anvix run :package                   # Linux release archive in .anvix/dist
bash tools/test-package.sh .anvix/dist/*.tar.xz
```

The root [BUILD.ts](BUILD.ts) declares the native SDK graph. It reuses the
archive URLs and SHA-256 pins from MODULE.bazel and the scripts in
third_party/media. [rules/sdk.ts](rules/sdk.ts) runs under Bun after Anvix
type-checks the build rules. It can reuse downloaded archives from the
default Linux Bazel repository cache or a `PLICO_DOWNLOAD_CACHE` directory
containing `<sha256>/file`. Missing files are fetched over HTTPS. All archives
must pass the same SHA-256 check. No Bazel command or bazel-bin output is
required.

Anvix stores SDKs in .anvix/cache and uses .anvix/cargo for Rust builds.
Each SDK declares the files it publishes in BUILD.ts. A script change keeps
the same SDK path when the published files and permissions stay identical.
Enabling this for the first time can cause a one-time rebuild.
`:player` builds the actual executable. Use `--debug` for the Cargo dev
profile or omit it for release. The `:cargo` launcher forwards arguments
directly to Cargo with the SDK environment. Both build systems use the same
Linux packaging and relocation checks. The existing Bazel archive stays in
target/dist. Use Bazel for macOS or the Vulkan-disabled configuration.

## Workspace layout

- `apps/player` holds the Rust binary, its C bridge and checked-in bindings.
  Run just this package with `bazel run //apps/player:check`. The root `//:player` alias points to `//apps/player:player`
  and `//:check` tests the whole Cargo workspace.
- `third_party/media` owns native build flags. Source hashes live in
  `MODULE.bazel`.
- `tools/bazel` contains the native build rule and Cargo launcher.
- The root Cargo workspace owns Rust dependencies and incremental builds.
  `xtask` has its own lockfile for binding generation.

`bazel build //:player` builds the launcher and libraries. Use
`bazel run //:cargo -- build --locked --workspace`
to compile the Rust executable without launching it. Cargo runs outside the
Bazel action cache. Native builds use the host compiler and development
binaries reference local library paths. Rebuild after moving the checkout.

### Source snapshot

A source archive includes the exact Plico crates referenced by `Cargo.lock`
under `framework/`, with their license files. The included Cargo configuration
uses those sources even if the upstream Git revision is unavailable. Use the
same Bazel commands as above. Registry dependencies and Bazel inputs
still need downloads or local caches.

To produce an archive from a Git checkout that can resolve the pinned framework,
stage any new or deleted files first. Run `python3 tools/package-source.py`
with Python 3.11+ and GNU tar. It copies the working versions of tracked files
and writes a tar.xz and SHA-256 checksum in `target/source/`. Cargo temporarily
vendors all locked dependencies, but only the framework travels with the source.

### Linux test archive

```sh
bazel run //:package
tools/test-package.sh target/dist/plico-player-0.1.0-linux-x86_64.tar.xz
```

The first command builds the release executable and writes a tar.xz and
SHA-256 file to `target/dist`. Extract the archive and run `bin/plico-player FILE`.
Keep the adjacent `lib/` directory intact. FFmpeg, libplacebo, libass and
their private shader libraries load relative to the binary without a build environment.

To add **Plico Player** to the application menu and **Open With** for local
videos, music and playlists, run the following from the extracted directory.

```sh
python3 desktop.py install
```

This writes a per-user launcher under `$XDG_DATA_HOME/applications`
(default `~/.local/share/applications`). It leaves your default associations
alone. Keep the extracted directory in place. Repeat the command if you move
it or switch builds. Run `python3 desktop.py remove` before deleting the
directory to unregister the launcher. Python is only needed for registration.

Opening more local files from the desktop replaces the queue in the shared
window. Use the **New Window** desktop action or run `bin/plico-player FILE`
for an independent player. On Linux, `--reuse FILE...` targets the shared
window and `--enqueue FILE...` adds to its queue without interrupting playback.
Without files, `--reuse` raises that window and `--enqueue` opens a file picker.
Both can start the shared player. Handoff uses the current D-Bus session.
Without a session bus, or when passing a network URL, launches stay independent.

This is a native test build for a compatible Linux distribution. The host
provides Vulkan and its drivers, ALSA, OpenSSL, fonts and desktop libraries.
See `host-libraries.txt` for the build host's resolved system dependencies.
Build on the oldest target distribution to control the glibc requirement.
The archive includes native media notices and dependency metadata. Review
third-party license obligations and corresponding sources before publishing.

The second command tests a relocated copy under Xvfb with a private D-Bus
session, an empty home and no checkout visible under `/home`. It checks the
checksum, playback clock and rendered pixel color. It needs bubblewrap, Xvfb,
xauth, FFmpeg with libx264, dbus-run-session, gdbus, xdotool and ImageMagick.
It also registers and removes a launcher in the private home and tests opening
two files with GIO. Install Python 3, gio and desktop-file-utils for this step.
Pass a second argument to save the captured PNG.

## macOS development

Use macOS 14 or newer, Xcode Command Line Tools and the build prerequisites above.
Install the platform libraries and point the Vulkan loader at MoltenVK.

```sh
brew install pkgconf zstd molten-vk vulkan-loader vulkan-headers freetype harfbuzz fribidi libunibreak
export VK_ADD_DRIVER_FILES="$(brew --prefix molten-vk)/etc/vulkan/icd.d/MoltenVK_icd.json"
bazel run //:check
bazel run //:player -- "/path/to/video.mp4"
```

The Mac path uses FFmpeg software decoding and MoltenVK for libplacebo.
Vulkan Video decoding and shared textures are currently available on Linux.
CI links the Mac binary and runs tests that do not require a GPU.
Run `bash tools/test-video.sh` on a Mac with Metal and a system FFmpeg CLI
to check frame colors, orientation, seeking and PNGs. On-device playback
has only been verified on Linux x86-64.

## Playback controls

The start screen offers files, folders and URLs. During playback, the top
toolbar moves excess tools into **More** as the window narrows. The central
seek buttons use the same interval as the arrow keys. Click the elapsed
time to jump to a specific position. Click the time after the slash to
cycle between total duration, remaining media time (−) and remaining
watch time at the current speed (≈). Watch time assumes uninterrupted
playback to the end of this file, ignoring pauses, buffering and repeats.
The choice is saved under **Settings → Playback clock**. Narrow windows
show elapsed time only, with the selected readout in its tooltip.

Open multiple media files from the file picker, drop them on the window, or pass
several paths on the command line. Playback advances in order and stops after
the last file. In **Settings → At end of file**, choose **Open next paused**
to load the next item's first or resumed frame without starting playback,
or **Stop on current item** to leave the queue untouched. Manual next and
previous still work. Explicit **Repeat one** (or **Repeat all** with just
one item) takes precedence. Seekable items replay in place, retaining
track selections, timing adjustments and picture settings.

Use **Sleep timer** in Settings or the playback context menu to pause once
after 15, 30, 45, 60 or 90 minutes. The countdown continues through pauses,
speed changes and track switches. Settings shows the remaining time.
**At end of item** stops at the next natural end, overriding repeat and
auto-advance once. An A–B loop must reach the file end for that option to
trigger. Choose **Off** to cancel. Timers are local to the window and do not
persist across restarts.

**Playlist** lets you jump to an item, append more files with
**Add…**, or switch between repeat off, all and one. In a narrow window the
playlist replaces the picture until you choose a file or close the list.
Each row’s **…** menu can move an entry, queue it next, keep only that entry
or remove it from the playlist. These actions never delete files. Reordering
keeps the current playback session, including when a path appears twice.

**Ctrl+Shift+F** (**Cmd+Shift+F** on macOS) opens playlist search. It
matches all space-separated terms in the displayed path, ignoring case.
For example, `season 03` can match a folder and an episode number.
Signed URL parameters stay out of search and tooltips. Use the up and
down arrows to choose a result, Enter to play it and Escape to clear
the query. Click the item counter to reveal the playing entry.

Filtering leaves playback order, queue numbering and M3U export unchanged.
**Sort** acts on the entire playlist. It can sort by file name or path
with numbers in natural order, reverse the list or remove duplicate entries.
Duplicate removal compares exact paths or complete URLs and keeps the
playing occurrence if it is repeated. These operations preserve the
playback position and remap shuffle history to the surviving entries.

Enable **Playlist → Shuffle** for a randomized playback order. It keeps
the current item playing and leaves the visible list and M3U export in
their original order. Each occurrence of a repeated path counts separately.
**Previous** retraces the most recent round of playback history. **Play
next** takes priority over the randomized queue. Newly appended files
are shuffled as a batch after existing entries. **Repeat all** reshuffles
each round without repeating the last entry immediately. **Repeat one**
only affects automatic advances. Turning shuffle off resumes normal order
from the current row.

Run `bash tools/test-shuffle.sh` with FFmpeg, libx264 and Vulkan for the
four-entry playback test with repeated paths and an explicit next item.

### Network streams

Choose **Open URL…** on the empty player or in the playback context menu.
**Ctrl+U** (**Cmd+U** on macOS) opens the same dialog. You can also pass
a quoted HTTP(S) media URL in place of a filename. With a queue open,
**Add to playlist** appends a URL without interrupting playback. Use a direct link to a
media file or HLS playlist. Web pages and URLs with embedded login credentials
are unsupported. **Cancel** interrupts connection or buffering and closes
the stream. If a read stalls, the player keeps the last picture visible and
shows **Buffering…** after about 400 ms. It resumes when data arrives.
Use **Retry** during a stall or after an error to reopen the same URL.
For seekable sources, the player requests the last playback position, even
if an intermediate reconnect failed. A live stream opens at the server's
current starting point. Retry preserves play/pause, picture settings, valid
A–B loops, audio and both subtitle selections, attached files and sync offsets
in memory. It matches embedded tracks by metadata before using stream numbers
to break ties. If an embedded audio track disappears, the player tries the
preferred audio language. Missing subtitles stay off. A local file that can
no longer be opened reports an error without blocking video playback.
Opening a URL as a new item starts with the normal language preferences.

HLS video on demand can seek by segment time without HTTP byte ranges.
Live playlists without a known duration have no seek bar. Run
`bash tools/test-network.sh` for local HTTP fixtures covering stalls,
a premature disconnect, a failed retry, dual-subtitle recovery and HLS seeking.
`bash tools/test-music.sh` also tests paused reconnects with reordered audio
tracks and a removed sidecar on a private PulseAudio output.

Network reads and software decoding run on the playback worker so a slow
server cannot block the Vulkan presentation thread. libplacebo still renders
the frames. Audio and video share a demuxer. The player keeps up to 8 MiB
of recent compressed packets for nearby seeks and audio switches. Unread
packets can extend the window to 32 MiB of payload or 4,096 packets. Seeking
outside the window depends on the input and server range support. Embedded
subtitles still open an independent reader when selected.
Network items skip timeline thumbnails and local subtitle discovery.
They are excluded from Recent. Saving their full URLs requires confirmation.
The UI hides URL queries outside the input dialog. FFmpeg diagnostics and
command-line arguments can contain full URLs.

### Folders and local playlists

Enable **Settings → Queue related episodes** to discover local episodes when
opening one video. The player starts the selected file immediately and
scans its folder in the background. This is off by default. Manually selected
lists, appended files, folders, M3U files and streams retain their own order.

The scanner matches the title and season in names like `Show.S01E02.Title.mkv`,
`Show EP02.mp4`, `剧名第02集.mkv` and `Show - 02 [1080p].mkv`. It sorts by
episode number and keeps the selected version of the current episode. For
other duplicates it prefers the same container extension, then filename.
Common sample and trailer labels are skipped. Matching is filename-based,
so use an explicit playlist for ambiguous numbers or inconsistent titles.
The scan ignores subdirectories and symlinks and stops at 50,000 entries.

Use **Open Folder…**, drop a folder or pass it on the command line to play
recognized media files directly inside it. Each folder is sorted by filename
in natural order (Episode 2 before Episode 10). Subfolders, images and
subtitle files are excluded. **Playlist → Folder…** appends to the current
queue without interrupting playback.

Use **Open…** for a UTF-8 M3U or M3U8 file, or **Add…** to append its entries.
Relative paths resolve against the list's directory. Local file URLs, a UTF-8
BOM, comment lines, repeated entries and explicit ordering are supported.
You can mix local files and HTTP(S) media links, including links to HLS
streams. The player previews up to three hosts and waits for confirmation
before installing a list with online entries. Cancel keeps your current queue.
Missing local files, unsupported local media extensions, nested local lists,
local HLS manifests and URLs with login credentials reject the whole import.
Media contents are checked at playback time.

**Playlist → Save…** writes a UTF-8 list using relative paths for media
in or below the destination directory, and absolute paths otherwise. Include
the `.m3u8` or `.m3u` extension. Each list is limited to 8 MiB and 50,000 entries.
Saving a list with online entries requires confirmation because the file
includes full URLs in plain text. Keep lists with signed links private.

### Keyboard media controls

When either player window has focus, the combined Play/Pause key toggles
playback. Dedicated Play and Pause keys set the requested state even when
pressed twice. Stop pauses and returns to the beginning on seekable media.
Previous and Next navigate the playlist. Hold Rewind or Fast Forward to
repeat the configured arrow-key seek interval.

These keys work independently of custom shortcuts. The player does not
grab keys globally. On Linux, desktops that intercept media keys can
control playback through MPRIS.

### Linux desktop media controls

During playback the player publishes an MPRIS session on the user bus.
Desktop media controls can play, pause, stop, skip, seek, adjust volume
and speed, shuffle or repeat. Each process owns its own player name.
Picture in picture shares that session. The desktop receives the track
title, artist, album and duration when available. Local paths and stream
URLs are not exported as metadata. Opening new URLs over D-Bus is disabled.

Run `tools/test-window.sh` with Xvfb, xfwm4, xprop, xdotool, dbus-run-session
and FFmpeg to verify main window stacking across maximize and restore.
With xclip and gdbus installed it also checks URL editor paste and clipboard playback.

Run `tools/test-mpris.sh` with Xvfb, xauth, gdbus, dbus-run-session, FFmpeg
and Vulkan. It launches the player on a private display and bus and drives
two video files from another process. With xmessage and xdotool available,
`PLICO_TEST_VISIBILITY=1 bash tools/test-mpris.sh` also covers the window
and checks pause, resume, manual overrides and picture in picture.
With xdotool, a C compiler and X11/Xfixes development headers,
`PLICO_TEST_CURSOR=1 bash tools/test-mpris.sh` reads actual cursor alpha
during idle playback, movement, pause and resume.
Set `PLICO_TEST_SHORTCUTS=1` to check search field isolation and verify
mute, seek and shuffle shortcuts against desktop properties while paused.
It also exercises Shift+wheel seeking, separate and combined playback keys,
Stop, playlist navigation and transport seeking across the main and mini windows.
`PLICO_TEST_REBIND=1` records a new mute binding in a private profile and
checks it in two independent player processes using xdotool.

Floating controls, including picture-in-picture, and playback notices use Plico's Liquid Glass over
the movie. Disable **Glass controls** in Settings to use solid panels. The
system's Reduce Transparency setting also forces solid panels.
Hidden controls stop sampling the video. The effect stays out of PNG exports.

### Timeline and mouse

Hover over the timeline to see the target time and chapter. For seekable local
videos, a 90 ms hover also requests a thumbnail. Dragging previews the target
without seeking the playing file until release. **Play** restarts an ended video.

Previews use an independent software decoder and a libplacebo renderer.
Normal previews sample every quarter second at up to 320 × 180. Hold **Shift**
while dragging for fine control. Each logical pixel moves at most 10 ms, and
the preview requests the exact target with a millisecond timestamp. Switching
speeds mid-drag keeps the current target. A cancelled drag leaves playback alone.
Nearby forward requests continue decoding from the current frame.
While scrubbing, the worker finishes the current sample and skips straight to
the latest request. A nearby cached image can bridge up to 300 ms of decoding
without changing the target time. The worker releases its decoder and renderer
after eight idle seconds and retains up to 24 thumbnails per open file.
If preview decoding fails, the time and chapter remain available.

Click the elapsed time, choose **Jump to time…** from the playback context
menu or press **Ctrl+J** (**Cmd+J** on macOS). Enter seconds, `mm:ss` or
`h:mm:ss` with up to three decimal places. For example, `1:23.500` seeks
to 83.5 seconds. Prefix with `+` or `-` for an offset from the position when
the dialog opened. **Enter** seeks without changing pause state. **Escape**
cancels. The dialog is available for seekable media with a known duration.

Click the playback area to play or pause after a 280 ms double-click window.
Double-click to toggle fullscreen without changing playback. Dragging cancels
the click. Right-click for playback actions or scroll to adjust volume by five
percentage points per wheel notch.

Scroll horizontally over the picture or hold **Shift** while using the wheel
to seek. Shift+wheel up goes forward and down goes back. One notch uses the
same interval as the arrow keys. A continuous swipe previews the target time
and seeks once on release (or after 125 ms of inactivity). The initial axis
of a trackpad swipe separates volume from seeking. This works in both windows
and keeps paused playback paused. Streams without a seekable duration ignore
horizontal seeking.

Choose **Picture in picture** in the video context menu to move playback
and subtitles into a resizable mini window. It requests always-on-top stacking
where the window manager supports it. The main window retains the timeline
and playlist and can be minimized. Click the video or press Space to pause,
scroll to adjust volume and press M to mute. The mini window accepts the
same rotation, seek, volume, frame-step, chapter and playlist navigation
shortcuts as the main player. When rotation, cropping or a different movie
changes the picture ratio, the mini window refits once, retaining its longer
edge within screen and minimum size limits. Double-click, press Escape or
choose **Return** to restore the player. Closing the main window exits both.

**Settings → Pause video when hidden** is off by default. When enabled,
the player pauses seekable video with a known duration if the host reports
the entire window as occluded. It resumes on reveal only if this feature
paused playback. A manual pause, stop or frame step cancels automatic
resume. Playing manually while covered continues playback. Losing focus
alone has no effect. Music and picture in picture are exempt.

Occlusion notifications depend on the window system. This behavior has
been tested with full coverage on X11. A compositor may not report hiding
or minimizing a window, particularly on Wayland.

On Linux, playback requests a sleep inhibitor from the desktop portal.
Video also requests that the display stay awake, including in picture in
picture. Pausing, reaching the end or closing the file releases the request.
If the portal API is missing, video can use the freedesktop screensaver
service instead. Music never requests a display inhibitor. The desktop
decides whether to honor requests. Run `tools/test-power.sh` with FFmpeg,
Vulkan and dbus-run-session to check the lifecycle on a private bus.

Windowed and fullscreen videos use floating controls. Moving the pointer or
pressing Tab reveals them. They fade after two seconds of inactivity during
playback without resizing the picture or repositioning subtitles. The
pointer hides over idle video, including picture in picture. Moving it
even one pixel brings it back. Pausing,
scrubbing or hovering over the controls keeps them visible. Seek, volume
and speed shortcuts show brief on-screen feedback.

Disable **Settings → Auto-hide video controls** for a fixed windowed layout
with the controls outside the video. Music and open side panels always use
the fixed layout. Fullscreen video keeps its floating controls.

Volume, mute and speed carry across files and restarts. Open the speed
selector for common presets, or choose **Custom…** and enter a multiplier
from 0.25 to 4 with up to two decimal places. Press Enter to apply or
Escape to cancel. The bracket keys step to the nearest preset in that
direction and **0** resets to 1×. MPRIS accepts the same range and rounds
to the nearest hundredth. Changing speed leaves paused playback paused.

FFmpeg atempo preserves pitch while the presentation clock follows the
audio device. Below 0.5× and above 2× the player chains two tempo filters.
At high rates, smooth video still depends on decoding throughput.

Press **F1** or open **Settings → Shortcuts** to search the main window's
key bindings by action, group or key. Try `frame` or `subtitle delay`.
Typing in the search box leaves playback alone. Click a key label, press a
new combination, then choose **Save**. It replaces every alias for that
action. A conflict identifies the command you need to remap first.
**Default** followed by **Save** restores one command. **Reset all** restores
the entire map after confirmation. F1 and Escape stay fixed, and Tab
navigates controls. Picture in picture follows the same play, mute and
return bindings. Changes persist separately from playback settings.
The table below lists the defaults.

| Key | Action |
| --- | --- |
| F1 | Search keyboard shortcuts |
| Ctrl+O (Cmd+O on macOS) | Open files or playlists |
| Ctrl+Shift+O (Cmd+Shift+O on macOS) | Open a folder |
| Ctrl+S (Cmd+S on macOS) | Save the playlist |
| Space | Play / pause |
| Ctrl+U (Cmd+U on macOS) | Open a media URL |
| Ctrl+V (Cmd+V on macOS) | Open copied text containing HTTP(S) links, absolute file paths or local file URIs, one per line (up to 128). Confirm online sources before playback. Text fields retain normal paste. |
| Ctrl+P (Cmd+P on macOS) | Enter or leave picture in picture |
| Ctrl+B (Cmd+B on macOS) | Bookmark the current position in a local file |
| B | Open or close Bookmarks |
| Ctrl+J (Cmd+J on macOS) | Jump to a time or relative offset |
| Ctrl+, (Cmd+, on macOS) | Open or close Settings |
| Left / Right | Seek by the configured interval (default five seconds) |
| M | Mute / unmute |
| `[` / `]` / `0` | Slow down / speed up / restore 1× |
| H | Show or hide recent files |
| Up / Down | Adjust volume by 5% |
| P | Show or hide the playlist |
| Ctrl+Shift+F (Cmd+Shift+F on macOS) | Search the playlist |
| Ctrl+Shift+S (Cmd+Shift+S on macOS) | Toggle shuffle |
| T | Show or hide Tracks, including the chapter selector |
| E | Show or hide audio effects |
| Ctrl + Left / Right (Cmd on macOS) | Previous / next chapter, keeping pause state |
| I | Inspect media information and active decoder |
| J / K | Advance / delay audio by 50 ms |
| Z / X | Advance / delay the selected search track by 100 ms |
| V | Show video controls, including aspect ratio, rotation and six picture controls |
| Ctrl + wheel (Cmd on macOS) | Zoom around the pointer |
| Ctrl + = / + / − (Cmd on macOS) | Zoom in or out in 10 percentage point steps |
| Ctrl + 0 (Cmd on macOS) | Reset zoom and pan, preserving the crop |
| R or Ctrl + R (Cmd + R on macOS) | Rotate clockwise by 90°. Use the modified shortcut while a selector has focus. |
| `,` / `.` | Pause and step back / forward one frame |
| L | Set loop start, set end and repeat, then clear |
| C | Save the current video frame as PNG without controls or subtitle overlays |
| Shift+C | Save the current frame with visible subtitles |
| A | Cycle embedded and external audio tracks |
| Ctrl+Shift+A | Load a local soundtrack for the current seekable video |
| S | Cycle subtitles, including Off |
| Shift+S | Hide or restore subtitles without changing tracks or timing. Use the right-click subtitle menus to toggle each lane independently. |
| Ctrl+F (Cmd+F on macOS) | Browse or search the selected subtitle track |
| Shift+Left / Shift+Right | Restart the current line or go to the previous / next subtitle |
| Page Up / Page Down | Previous / next file |
| Ctrl + 9 | Fit window to the current picture, removing unused space |
| Ctrl + 1 / Ctrl + Shift + 1 / Ctrl + 2 | Actual / half / double video size |
| Ctrl + T | Toggle always on top for this main window session (where supported by the window manager). The mini player stays independent. |
| Ctrl + Shift + M | Maximize or restore the window outside fullscreen |
| F or F11 / Escape | Toggle fullscreen / close a panel or leave fullscreen |

When the timeline has keyboard focus, its arrow keys adjust the slider
directly. Chapter boundaries are marked below the timeline. Hover to see the
chapter title, or open Tracks to jump by timestamp and name. Previous returns
to the start of the first chapter when already in that chapter. Navigation
stops at the file boundaries.

## Picture controls

The player corrects non-square video pixels before applying rotation,
including quarter turns stored in a video frame or container.
Right-click **Window** to fit the window to the current picture or request
half, actual or double size. Actual size maps each rendered video pixel to one
display pixel, accounting for desktop scaling, rotation and cropping. Controls
and the sidebar occupy additional space. The player reserves 10% of each known
display dimension for desktop chrome when requesting a specific scale.
Window-manager minimums and the sidebar's minimum video width still apply.
Use these actions in a restored window outside picture in picture. Resizing
the window by hand remains unrestricted by the video's aspect ratio.

Press V for video controls. **Aspect ratio** changes the shape of the full
picture. **Center crop** removes edges to fit a ratio without stretching the
remaining picture. Choose Original to clear either setting. Manual rotation
applies after cropping. Mirror swaps left and right on the displayed picture,
and Flip swaps top and bottom. These controls also affect previews and PNGs.

**Shift-drag** in the main video to frame a custom crop. Release to keep
the selected region, excluding letterboxing. The selection uses the current
zoom and pan, then fits the result. Repeat to trim further. Press **V** and
choose **Clear custom crop** to return to the preset crop. Changing the
center crop also clears the selection. The original file stays untouched.

Use **Zoom** in Video to magnify the cropped picture from 100% to 400%.
Drag the picture to pan, including in picture-in-picture. **Fit** restores
the full cropped view. Zoom changes the sampled area without increasing
the output dimensions. Captions stay anchored to the viewport.

**Save with subtitles…** in Video or **Shift+C** freezes the frame and
visible cues before opening the file dialog. The main window, mini player and PNG writer share
the same subtitle layers, including line breaks. Extra clearance for the
floating toolbar, controls and letterbox bars are excluded from the PNG. Press **C** for the clean picture.

### HDR sources on an SDR display

When the stream reports PQ or HLG, **I** shows its transfer function and
**V** offers HDR to SDR tone mapping. **Auto** keeps libplacebo's defaults.
Compare BT.2390, Reinhard and Hable on a paused frame to choose how highlights
and midtones are reproduced. The selection applies to the current video,
including previews and PNGs. SDR frames bypass this override. The output
is 8-bit sRGB, including on an HDR desktop. Native HDR output is not enabled.

Run `bash tools/test-hdr.sh` with an FFmpeg CLI that has 10-bit libx265
support. It checks PQ, HLG and BT.709 gray ramps, then compares paused PNGs
before and after tone mapping. Set `PLICO_TEST_GPU=NVIDIA` to compare against
Vulkan Video on a compatible HEVC Main 10 device.

### Color adjustments

Adjust brightness, contrast, saturation, hue, gamma and color
temperature for the current video. Hue is in degrees. Zero is neutral for
every slider. Set saturation to −100 for grayscale. **Reset** restores color
without changing rotation or aspect ratio. The libplacebo adjustments apply
to playback, paused frames, timeline previews and PNG exports.

## Music

Audio files and videos can share a playlist. Music uses the output device
clock and advances after the final queued samples play. Embedded artwork,
title, artist and album appear when available. The **Loop** panel (V) provides
A–B repeat. Use M to mute without stopping playback.

Place `song.lrc` beside `song.mp3` for synchronized lyrics. Repeated timestamps
replay the same line. Lines with equal timestamps appear together, and an
empty timed line clears the display. A positive `[offset:100]` advances all
lines by 100 ms. The final line stays visible for up to ten seconds unless
a later blank timestamp ends it sooner. Lyrics use the existing subtitle
delay, search and seek controls. Only line timing is supported.

### Audio output

Press **T** and choose **Output device**. The player starts with **System
default** and remembers a manual selection across files until you quit.
Choose **Refresh** after plugging in a device. Available routes depend on
the CPAL host. On Linux these are ALSA endpoints, which may differ from the
individual sinks listed by a desktop sound server.

Switching at the same sample rate transfers buffered audio and the playback
clock. A rate change requires seekable media. If an explicitly selected
device fails and cannot be reopened, playback pauses instead of automatically
switching to another output. Choose another device or reconnect it and press
**Play** to retry. The operating system can still reroute a shared endpoint.

### Channel routing, balance and equalizer

Press **E** or open **Tracks → Audio effects…** for music or video.
FFmpeg folds multichannel sources down to stereo. Keep stereo, swap the
two sides, average them to mono or send just the left or right channel to
both speakers for dual-language recordings. Balance attenuates one side.
**Center** restores equal levels. Routing and balance are saved separately
from EQ and crossfade over 10 ms at output, including already queued audio.

For EQ, choose
Flat, Voice, Bass boost, Treble boost or Night, or adjust the ten bands
from 32 Hz to 16 kHz. Each slider and the preamp support −12 to +12 dB.
Moving a slider enables processing. Uncheck **Equalizer** to bypass the
filters without losing the curve. **Reset** turns EQ off and zeros all
gains. The curve and bypass state persist across files and restarts.

Processing happens after speed conversion at the output device rate.
Bands at or above half that rate are skipped. Live changes crossfade over
10 ms after already queued audio drains. Boosting frequencies can cause
clipping, so reduce preamp gain for loud recordings.

On Linux, run `bash tools/test-music.sh` with a PulseAudio-compatible server,
pactl, the ALSA Pulse plugin, Vulkan and an FFmpeg CLI with libmp3lame and
libx264. It creates a temporary null sink and tests an MP3 with artwork, an
H.264 video and a FLAC file in one queue, including seek, speed and replay.
It also checks the first audible sample after applying positive and negative
audio offsets, including time stretching, and tests synchronization controls
while paused on a video with two audio tracks. It verifies equalizer gain
and sample counts after seeking at 0.5×, 1× and 1.5× speed. It also records
PCM from a second ALSA endpoint and tests output switching, simulated device
loss and recovery, and external soundtracks.

## Settings

Open **Settings → Sidebar on left** to move the panels to the other side.
Drag the gap between the picture and any sidebar to adjust its width
(272–520 logical pixels). Double-click the gap to reset it. Focus the
divider to use Left, Right, Home or End. All panels share the same side
and width across restarts. Narrowing the window temporarily limits the
sidebar to keep at least 400 pixels for playback. When both panes no
longer fit, the panel takes over until closed. Widening the window
restores the preferred width.

Open **Settings** in the header or the compact **More** menu. Choose a
keyboard seek interval (1, 5, 10, 30 or 60 seconds), change subtitle size
and position, or adjust what happens when opening a file. For plain text
on video, choose white, yellow, cyan or mint with a black or translucent
box, regular or thick outline, or no background. These settings apply to
both lanes. ASS and bitmap tracks retain their original colors and borders. Turning off
**Resume recent files** starts files at zero while still recording history.
Turning off **Auto-select external subtitles** keeps matching files in
**Tracks** for manual selection.

**Reset playback settings** also resets volume to 100%, unmutes and returns
to 1× speed with the equalizer off. Playback settings live under a separate key in the app's
`preferences.json`. Resetting them never clears or enables history.

## Recent files and resume

By default the player stores up to 50 absolute paths, durations and resume
points in the app data directory's `preferences.json`. Positions are saved
on pause, file change, clean shutdown and every ten seconds during playback.
Reopening a file within three seconds of either end starts it from the beginning.
Press **H** to open **Recent**. Search by file or folder name using one or
more words in any order. Use the arrow keys and Enter to reopen a match.
The **×** beside an entry forgets only that file and its resume point.
If it is playing, it stays out of history until opened again. Removing a
record leaves the file, playlist and bookmarks intact.

**Recent → Clear** removes saved entries and suppresses further recording
for the current file. **Disable and clear history** also stops recording
future files until re-enabled.

## Bookmarks

Press **Ctrl+B** (**Cmd+B** on macOS) to mark the current position, or
open **Bookmarks** from the playback context menu and click **Add**.
Gold ticks above the timeline mark saved positions. Hover near a tick
to see its label. Press **B** to browse this file’s bookmarks in time order.
Click a timestamp to seek without changing the pause state. **Edit** lets
you name the moment. **×** removes it.

Bookmarks are explicit saves, separate from Recent. Clearing or disabling
history leaves them intact. They store the absolute local file path, position
in milliseconds and optional name in `preferences.json`. Removing a file’s
last bookmark deletes its entry. Streams and non-UTF-8 paths are excluded.

## Tracks and chapters

Set audio, primary and secondary subtitle languages independently in **Settings**.
The primary defaults to **Automatic** and the secondary to **Off**. Set either
lane to **Off** to skip automatic selection without disabling manual loading.
For bilingual video, choose a language for each lane. A named secondary
language gets first choice over an automatic primary. A specific primary
language takes precedence when both request the same track. Secondary
subtitles require video.

Language preferences apply to the next file. Manual choices in **Tracks** last for
the current file. **Automatic** uses FFmpeg’s default audio and the existing
external subtitle order. A missing audio language falls back to the default.
When a specific subtitle language is selected, unmatched subtitles stay off.

Language matching reads stream tags and sidecar suffixes such as `ja`,
`jpn`, `zh-Hans` and `zh-TW`. Simplified and Traditional prefer an exact
script match, then generic Chinese. Within a match, full subtitles take
priority over forced or commentary tracks, then external over embedded.
Disabling external auto-selection still allows matching embedded subtitles.

Right-click the movie to switch audio, primary or secondary subtitles,
video angles and chapters without moving the picture or leaving fullscreen.
The dot marks the current selection. Each subtitle menu excludes the other
lane's track. The same menus can load external audio and subtitle files.

Use **Tracks** to switch video or audio, select subtitles, or jump to a chapter.

For seekable local files with several video streams, press **T** and use
**Video** to change camera angles. The player keeps the current time,
play/pause state, speed, audio, subtitles and picture settings. Audio pauses
briefly while the new decoder prepares a picture. If it cannot render at the
current position, the previous angle stays active. Timeline previews and
media information follow the selected track. Album covers are excluded.
The choice applies to the current session. Network renditions are not
offered as camera angles.

On Linux, run `bash tools/test-angles.sh` with the same prerequisites as
the music tests. Set `PLICO_TEST_GPU=NVIDIA` to exercise Vulkan Video and
software fallback in the same file. The tests check actual frame and
thumbnail colors and switch to a shorter track to check rollback.

Choose **Load audio…** to add a local soundtrack without replacing the video.
All audio streams from the file appear in the selector, with the preferred
language selected when available. Reloading a file refreshes its streams.
Playback position, pause state, speed and audio delay carry over when switching
tracks. The video continues if the soundtrack ends early. External tracks
last until the video is closed. Opening or dropping an audio file normally
still plays it as music.

The player looks alongside each file for `.srt`, `.vtt`, `.ass`, `.ssa`, `.sup` and `.lrc`
subtitles, in that order. For `Show.01.mkv`, exact matches such as
`Show.01.srt` take priority, followed by tagged files in alphabetical tag
order (e.g. `Show.01.en.forced.srt`, `Show.01.zh-Hans.SRT`). The stem must
match exactly. Extensions are case-insensitive. Automatic selection and the
**S** shortcut skip tracks that fail to open.

For local text subtitles up to 16 MiB, the player recognizes Unicode byte
order marks, checks UTF-8 and detects legacy encodings automatically.
If a short file looks garbled, use **Tracks → Encoding · Auto** to choose
GB18030/GBK, Big5, Shift JIS or another encoding. The setting follows that
file for this session, independently of the other subtitle track. Changing
it reloads the current cue and rebuilds search results on demand. A Unicode
byte order mark takes precedence. Conversion uses a temporary UTF-8 file
and leaves the original untouched. Larger files go directly to FFmpeg, except LRC which requires a local file up to 16 MiB.

**Load subtitles…** selects a
different file for the current session. Dropping subtitle files onto a playing
or paused video attaches them without replacing the queue. The last loaded
track becomes active.

When opening or appending media and subtitles together, explicit tracks
follow the new playlist entries through reordering, shuffle and replay.
One media file accepts any subtitle name. With several files, match the
filename stem first, then allow the language tags above. For example,
`Episode.02.zh-Hans.srt` follows `Episode.02.mkv` even from a separate
subtitle folder. Duplicate titles need a unique match in the same directory.
Unmatched files are reported and skipped.

**Playlist → Save…** preserves explicit subtitle associations in M3U and
M3U8, including files successfully loaded from the track pickers or dropped
onto the current video. The comments `#PLICO-SUBTITLE:` and
`#PLICO-SECONDARY-SUBTITLE:` precede the media entry they belong to.
Other players may ignore them. Repeated entries can carry different tracks.
Move files together with the playlist to preserve relative paths. External
paths outside the playlist folder are stored in plain text as absolute paths.

Each entry accepts up to 64 local subtitle paths. Missing subtitle files
are skipped with a warning. Subtitle URLs are rejected. The last playable
explicit file in each lane takes priority over automatic selection. Saving
does not capture embedded track selections, offsets or text encoding overrides.

For seekable videos with an active audio track, **Tracks → Audio delay**
adjusts sound by up to ±10 seconds. Use **J** when sound is late and **K**
when it is early. Positive values play sound later. The offset is measured
in media time, so 100 ms at 2× corresponds to 50 ms of wall time. It stays
in effect across seeks, speed changes and track switches. Use **Reset** to
remove it. Opening another file starts with zero offset.

Open **Tracks → Browse subtitles…** or **Browse secondary subtitles…**
to search a track. With both tracks enabled, the **Primary** and **Secondary**
tabs switch between them without changing playback. Each track retains its
own query and completed index until replaced. Click a row
to seek, or press Enter for the next match, wrapping to the first match.
The Previous and Next buttons use the filtered results. Shift+Left restarts
the current line, or goes to the previous line when pressed within 300 ms
of its start. Shift+Right skips to the next distinct start time. Both
shortcuts use the whole track. All jumps respect subtitle delay and preserve
pause state.

To correct a constant timing error, pause at the start of a spoken line,
find it in the subtitle search panel, and click **Sync** beside it.
The selected track's delay is replaced using the original cue time. The
video stays at the playhead and the other track keeps its timing. Only
lines within the ±60 s delay range can be aligned. **Reset** removes the
selected delay. Clicking the line itself still seeks.

**SRT…** exports a new UTF-8 SubRip file with the selected track's current
delay. Search filters do not limit the export. Lines ending before zero
are dropped and lines crossing zero start at zero. Choose a new filename
to protect the original. Styling is flattened and picture tracks cannot
be exported as text. Open the saved file with zero delay on the next play.

The first search or subtitle jump indexes the selected local track on a
separate worker. Indexing reads the file and may take time on large videos.
It stops at 100,000 entries or 16 MiB of text. ASS markup is stripped for
search. PGS provides timestamps only, without OCR. Network streams require a
local subtitle file and a seekable timeline for this feature.

For bilingual video, open **Tracks** (T) and choose **Secondary subtitles**
or **Load secondary subtitles…**. A track can only occupy one slot. Secondary
cues appear at the top, including in picture-in-picture and Shift+C exports.
The two tracks have independent delay and Off controls. Cycling (S) skips
the secondary track. Search, cue navigation and Z/X follow the last
selected search tab, falling back to the only active track. Each video starts
with the primary track selected for navigation. Explicit ASS positions in the primary track can overlap the
secondary text.

With subtitles enabled, **Tracks** lets you change their shared size (75–200%),
primary position and individual delays. A positive delay displays cues later. Delay is limited
to ±60 seconds and resets for each file. Size and position persist across restarts.
Changes also apply while paused. **Info** shows the container, bitrate,
video dimensions and average frame rate where available, along with the
active decoder, audio format, subtitles and file location. Video counters
show frames rendered by the playback worker and frames skipped for lateness.
The delay measures how far the selected frame timestamp trails the media
clock at scheduling time. These metrics exclude compositor presentation
and monitor refresh. Seek preroll is excluded from late skips.

On Linux, `bash tools/profile-controls.sh` compares solid and glass controls
using the same 1080p120 clip under Xvfb and xfwm4. It requires xdotool,
dbus-run-session, Python 3, FFmpeg with libx264 and GPU timestamp support.
The profiling build uses `PLICO_GPU_TIMER=1` and Perfetto frame events.
JSON output reports Plico GPU composition time, intervals between presented
frame events and whole-session decoder counters. Transition samples cover
220 ms around control visibility changes. GPU timings exclude decoder work
and display scanout. Xvfb timings do not measure physical monitor refresh.

Run `bash tools/test-pacing.sh` for a 120 fps video at 1× and 2×.
Set `PLICO_TEST_GPU` to a Vulkan Video adapter substring to use hardware
decode and simulate a 250 ms stall on the presenting thread. The music
suite runs the same rates with a CPAL audio clock on a private output.

SubRip, WebVTT and mov_text use the player's text overlay. ASS and SSA
video subtitles use libass for styling, positions, outlines, overlapping
dialogue and animation. Embedded TTF and OTF attachments are loaded for
the current track only (up to 128 fonts and 32 MiB total). The renderer
uses a 1920-pixel long edge and scales the overlay with the video. Size and
position adjustments may be overridden by explicitly positioned events.

Blu-ray PGS subtitles work in MKV and as standalone SUP files. The player
preserves palette alpha and object positions until the next display or clear.
Seeking backwards in SUP may require replaying subtitle segments from the
start. Seeking in embedded tracks can miss cues that began more than ten
seconds before the target.

Run `bash tools/test-pgs.sh` with Python 3, FFmpeg, libx264 and Vulkan to
test both formats, including a delayed first cue, palette, position, explicit
clear, backward seeks and subtitle switching during paused playback.

Run `bash tools/test-ass.sh` with FFmpeg, libx264, a Vulkan renderer and a
system font such as DejaVu Sans. The test generates external and embedded
ASS tracks and checks simultaneous captions, motion, seeking, font scaling,
timing offsets and switching subtitles off during paused playback.

Run `bash tools/test-tracks.sh` with an FFmpeg CLI that includes libx264.
It generates a temporary two-tone MKV, verifies the decoded audio frequencies,
and tests chapter timestamps and subtitle seeking for embedded and sidecar cues.
It also checks thumbnail colors after rapid requests and a file change.
Paused playback and thumbnail tests require a Vulkan renderer.

## Vulkan hardware playback

On Linux, the player selects one decode queue on the window adapter and
enables its supported H.264, HEVC and AV1 extensions. FFmpeg, libplacebo
and wgpu share that device.
FFmpeg's Vulkan planes are mapped in place. libplacebo converts the frame into
a wgpu texture, and Plico draws that texture into the window. Timeline
semaphores synchronize both handoffs. Other codecs and incompatible adapters
use the software decoder and RGBA upload path.

Press I to see the active decoder. On Linux, Settings → Hardware video
decoding is enabled by default. Turn it off to force FFmpeg software decoding
while keeping libplacebo rendering. Seekable local videos switch at the current
position, preserving the selected angle, audio, subtitles and pause state.
Non-seekable files pick up the preference on the next open. Network streams
always use software decoding.

Intel Mesa 25.0.7 is restricted to H.264
hardware decoding. On Intel ARL with that driver, the HEVC 8-bit fixture
rendered the wrong first frame and seeking in AV1 caused device loss. The
player falls back before submitting either codec to that driver. Other
driver versions still negotiate capabilities at runtime.

Some Intel Mesa versions need `ANV_VIDEO_DECODE=1` to expose Vulkan Video.
The startup log identifies the adapter and prints `FFmpeg Vulkan decode →
libplacebo → wgpu shared texture` when the first frame uses this path.

Each window keeps up to 16 MiB of libplacebo shader cache for its current
Vulkan device. Device changes discard it. The software decoder uses a separate
headless Vulkan renderer, initialized on demand and reused across playlist
items. It releases input/output textures on file switches. Decoders, decoded
frames, and timeline semaphores are per file. No shader data is written to disk
by the player.

To compare cold and warm renderer setup on Linux with an H.264-capable
Vulkan Video adapter, run `PLICO_TEST_GPU=NVIDIA bash tools/test-startup.sh`
or `ANV_VIDEO_DECODE=1 PLICO_TEST_GPU=Intel bash tools/test-startup.sh`.
Each probe opens the same 640×360 clip seven times. Round zero primes the
cache. Odd rounds create a fresh renderer context or shader cache and even
rounds reuse the original one. The software measurement includes file probing,
decode, rendering and download. The hardware measurement ends at submission
of the first shared texture. Pixel comparisons run after timing. Neither
measurement includes window presentation or audio startup.

The script below generates alternating red/green frames and a bordered H.264 clip
with a display matrix. It requires an FFmpeg CLI with libx264 and the
`-display_rotation` option. It checks software decoding, frame stepping,
automatic and manual rotation, cropping, mirroring, flipping, thumbnails,
PNG saving, repeated A–B playback and playlist advance. Set PLICO_TEST_GPU
to also check Vulkan Video, including playback after GPU readback and the
Plico image upload counter.

```sh
bash tools/test-video.sh
ANV_VIDEO_DECODE=1 PLICO_TEST_GPU=Intel bash tools/test-video.sh
```

For HEVC and AV1 at 8 and 10 bits, use an FFmpeg CLI with libx265 and
libaom-av1. The default run checks software decoding. The GPU selectors
are optional adapter name substrings. The hardware test requires both
codecs and validates every fixture frame, seeking, stepping and capture.
The fallback test needs an adapter with Vulkan Video but neither codec
enabled and checks that the playback worker delivers a software frame.

```sh
bash tools/test-codecs.sh
# Example on a dual-GPU host with a supported NVIDIA GPU and Intel Mesa 25.0.7
ANV_VIDEO_DECODE=1 PLICO_TEST_GPU=NVIDIA PLICO_TEST_FALLBACK_GPU=Intel bash tools/test-codecs.sh
```

Run `bash tools/test-formats.sh` with a full host FFmpeg installation
(including libtheora and libvpx) and Vulkan. It decodes and renders a red to
green transition across AVI, GIF, ProRes MOV, MPEG-TS, WMV, FLV, FFV1, Ogg
and VP9 WebM. The player uses libswscale to unpack software YUYV422,
UYVY422, YVYU422 and PAL8 frames before upload. Vulkan Video frames bypass
this conversion.

The CPAL test plays sound and needs at least four seconds of audio.

```sh
PLICO_TEST_AUDIO=/path/to/audio.wav bazel run //:check -- cpal_ -- --ignored --test-threads=1
```

## Updating the FFmpeg, libplacebo and libass bindings

Normal builds use the checked-in `apps/player/src/placebo/sys.rs` and
`apps/player/src/ffmpeg/sys.rs`. Only regeneration
requires libclang and rustfmt. The generator has a separate Cargo lockfile
and reads the headers selected by pkg-config. The native build rejects a
different `PL_API_VER` or FFmpeg library ABI major. The current FFmpeg library
majors are avformat 61, avcodec 61, avutil 59, avfilter 10 and swresample 5.

When upgrading either library, update the dependency and lockfile and regenerate on Linux
x86-64 with the matching development headers. Review and commit the diff
after running the hardware test above.

```sh
bazel run //:cargo -- xtask bindings
bazel run //:check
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
  bazel run //:player -- "/path/to/video.mp4"
```

## License

Plico Player is licensed under GPL-3.0-or-later. Plico and the native
libraries retain their own licenses. Bazel downloads upstream sources and builds
shared libraries locally.
