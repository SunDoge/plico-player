mod audio;
mod ffmpeg;
#[cfg(target_os = "linux")]
mod gpu;
mod native;
mod placebo;
mod playback;
mod view;

use std::path::PathBuf;

use plico_desktop::WindowOptions;
use plico_tree::TreeSource;
use snafu::{ResultExt, Snafu};

#[derive(usage_rs::Cli)]
#[usage(
    name = "plico-player",
    about = "Play local video files in a Plico window"
)]
struct Options {
    /// Local file to open on launch.
    file: Option<PathBuf>,
}

#[derive(Debug, Snafu)]
enum Error {
    #[snafu(display("Could not open Plico Player: {source}"))]
    Window { source: plico_desktop::DesktopError },
}

fn main() -> Result<(), Error> {
    let options = Options::parse();
    let player = view::PlayerView::with_initial_file(options.file);
    let run = || {
        plico_desktop::run_source(
            TreeSource::new(player),
            WindowOptions::new()
                .title("Plico Player")
                .initial_inner_size(960, 620)
                .min_inner_size(390, 300),
        )
        .context(WindowSnafu)
    };
    #[cfg(target_os = "linux")]
    return plico_wgpu::WgpuWindow::with_device_factory(std::rc::Rc::new(gpu::window_device), run);
    #[cfg(not(target_os = "linux"))]
    run()
}
