mod ass;
mod audio;
mod ffmpeg;
#[cfg(target_os = "linux")]
mod gpu;
mod history;
mod icons;
mod language;
mod media;
mod native;
mod placebo;
mod playback;
mod preferences;
mod startup;
mod subtitles;
mod view;

use std::path::PathBuf;

use plico_desktop::WindowOptions;
use plico_tree::TreeSource;
use snafu::{ResultExt, Snafu};

#[derive(usage_rs::Cli)]
#[usage(
    name = "plico-player",
    about = "Play media files or URLs in a Plico window"
)]
struct Options {
    /// Open local files in the shared desktop window on Linux.
    #[usage(long)]
    reuse: bool,
    /// Add local files to the shared desktop playlist on Linux.
    #[usage(long)]
    enqueue: bool,
    /// Local files or HTTP(S) media URLs to play in order.
    files: Vec<PathBuf>,
}

#[derive(Debug, Snafu)]
enum Error {
    #[snafu(display("Could not open Plico Player: {source}"))]
    Window { source: plico_desktop::DesktopError },
}

fn main() -> Result<(), Error> {
    let options = Options::parse();
    #[cfg(target_os = "linux")]
    let launcher = if (options.reuse || options.enqueue)
        && !options
            .files
            .iter()
            .any(|path| path.to_str().is_some_and(|raw| raw.contains("://")))
    {
        match view::launch::Launcher::acquire(&options.files, options.enqueue) {
            Ok(Some(primary)) => Some(primary),
            Ok(None) => return Ok(()),
            Err(error) => {
                eprintln!("Could not reuse the desktop window ({error}), opening separately");
                None
            }
        }
    } else {
        None
    };
    let player = view::PlayerView::with_files(options.files).with_preferences();
    #[cfg(target_os = "linux")]
    let player = player.with_launcher(launcher, options.enqueue);
    #[cfg(target_os = "macos")]
    let player = player.with_launcher(Some(view::launch::Launcher::new()), false);
    let run = || {
        // Both windows dispatch shortcuts to the same transport and OSD deadlines.
        let clock = std::sync::Arc::new(plico::SystemClock::default());
        let factory = player.pip_factory(clock.clone());
        let sizing = player.sizing_extension();
        plico_desktop::run_windows(
            vec![(
                Box::new(TreeSource::with_clock(player, clock)),
                WindowOptions::new()
                    .title("Plico Player")
                    .initial_inner_size(960, 620)
                    .min_inner_size(390, 300),
            )],
            plico_desktop::EventLoopOptions {
                factory: Some(factory),
                extensions: vec![sizing],
            },
        )
        .map(|_| ())
        .context(WindowSnafu)
    };
    #[cfg(target_os = "linux")]
    return plico_wgpu::WgpuWindow::with_device_factory(std::rc::Rc::new(gpu::window_device), run);
    #[cfg(not(target_os = "linux"))]
    run()
}
