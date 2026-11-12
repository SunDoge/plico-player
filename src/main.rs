mod icons;

use plico::{BoxShadow, Shortcut, Theme, prelude::*};
use plico_desktop::{HostAction, HostView, SurfaceSource, WindowCommand, WindowOptions};
use plico_video::{GpuPlayer, PlayerOptions, Snapshot};
use snafu::Snafu;
use std::{collections::VecDeque, path::Path};

#[derive(usage_rs::Cli)]
#[usage(
    bin = "plico-player",
    about = "A small libmpv player built with Plico",
    version
)]
struct Args {
    /// Local media path or network URL.
    input: Option<String>,
    /// Disable audio output (useful in headless environments).
    #[usage(long)]
    muted: bool,
}

#[derive(Debug, Snafu)]
enum Error {
    #[snafu(display("could not initialize libmpv: {source}"))]
    Player { source: plico_video::Error },
    #[snafu(display("player window failed: {source}"))]
    Window { source: plico_desktop::DesktopError },
}

struct PlayerView {
    player: GpuPlayer,
    source: Option<String>,
    title: String,
    muted: bool,
    volume_before_mute: f64,
    status_key: StatusKey,
    actions: VecDeque<HostAction>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct StatusKey {
    position_tenth: u64,
    duration_tenth: u64,
    loading: bool,
    paused: bool,
    ended: bool,
    hwdec: Option<String>,
    error: Option<String>,
}

impl StatusKey {
    fn from_snapshot(status: &Snapshot) -> Self {
        Self {
            position_tenth: (status.position.max(0.) * 10.) as u64,
            duration_tenth: (status.duration.max(0.) * 10.) as u64,
            loading: status.loading,
            paused: status.paused,
            ended: status.ended,
            hwdec: status.hwdec.clone(),
            error: status.error.clone(),
        }
    }
}

impl PlayerView {
    fn open_picker(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("Video", &["mp4", "mkv", "webm", "mov", "avi", "m4v"])
            .add_filter("Audio", &["mp3", "flac", "m4a", "aac", "ogg", "wav"])
            .pick_file()
        {
            self.load(path.to_string_lossy().into_owned());
        }
    }

    fn load(&mut self, source: String) {
        if let Err(error) = self.player.load(source.clone(), None) {
            eprintln!("plico-player: {error}");
            return;
        }
        self.title = display_title(&source);
        self.source = Some(source);
    }

    fn toggle_pause(&mut self, status: &Snapshot) {
        if status.ended {
            let _ = self.player.seek(0.);
            let _ = self.player.pause(false);
        } else {
            let _ = self.player.pause(!status.paused);
        }
    }

    fn toggle_mute(&mut self, status: &Snapshot) {
        if self.muted {
            let _ = self.player.volume(self.volume_before_mute.max(0.05));
            self.muted = false;
        } else {
            self.volume_before_mute = status.volume.max(0.05);
            let _ = self.player.volume(0.);
            self.muted = true;
        }
    }

    fn seek_relative(&self, status: &Snapshot, delta: f64) {
        let end = if status.duration > 0. {
            status.duration
        } else {
            f64::MAX
        };
        let _ = self.player.seek((status.position + delta).clamp(0., end));
    }
}

impl HostView for PlayerView {
    fn poll_updates(&mut self) -> bool {
        let next = StatusKey::from_snapshot(&self.player.snapshot());
        let changed = next != self.status_key;
        self.status_key = next;
        changed
    }

    fn take_host_action(&mut self) -> Option<HostAction> {
        self.actions.pop_front()
    }

    fn on_unhandled_key(&mut self, key: &plico_desktop::KeyEvent) -> bool {
        let status = self.player.snapshot();
        if Shortcut::new(" ", Modifiers::empty()).matches(key)
            || Shortcut::new("Space", Modifiers::empty()).matches(key)
        {
            self.toggle_pause(&status);
        } else if Shortcut::new("ArrowLeft", Modifiers::empty())
            .repeating()
            .matches(key)
        {
            self.seek_relative(&status, -5.);
        } else if Shortcut::new("ArrowRight", Modifiers::empty())
            .repeating()
            .matches(key)
        {
            self.seek_relative(&status, 5.);
        } else if Shortcut::new("f", Modifiers::empty()).matches(key) {
            self.actions
                .push_back(HostAction::Window(WindowCommand::ToggleFullscreen));
        } else if Shortcut::new("m", Modifiers::empty()).matches(key) {
            self.toggle_mute(&status);
        } else if Shortcut::primary("o").matches(key) {
            self.open_picker();
        } else {
            return false;
        }
        true
    }

    fn theme(&self) -> Theme {
        Theme {
            foreground: 0xf4f7fb,
            surface: 0x0b0e14,
            accent: 0x4f8cff,
            on_accent: 0xffffff,
            muted: 0x929baa,
            panel: 0x121720,
            control: 0x1a202b,
            selection: 0x20355c,
            border: 0x2a313d,
            control_hover: 0x252d39,
            control_pressed: 0x303a49,
            accent_hover: 0x6a9fff,
            accent_pressed: 0x3a76e8,
            focus: 0x568be8,
            info: 0x79a8ff,
            success: 0x55c98d,
            warning: 0xf2b760,
            danger: 0xff6b73,
            metrics: plico::Metrics::compact(),
        }
    }

    #[component]
    #[rustfmt::skip]
    fn show(&mut self, cx: &mut UiContext) {
        let status = self.player.snapshot();
        column(cx).width_percent(100.).height_percent(100.).padding(16.).gap(12.)
            .background(Color::Surface) + |cx|
        {
            row(cx).width_percent(100.).height(36.).gap(10.).align(Align::Center) + |cx| {
                icon(cx, &icons::CLAPPERBOARD).size(19., 19.).color(Color::Accent);
                text(cx, "Plico Player").font_size(15).weight(700);
                text(cx, &self.title).width(0.).grow(1.).min_width(0.).ellipsis(true)
                    .font_size(13).color(Color::Muted);
                if button(cx).icon(&icons::FOLDER_OPEN).aria_label("Open media").ghost()
                    .width(34.).height(32.).clicked()
                {
                    self.open_picker();
                }
            };

            column(cx).key("video").width_percent(100.).height(0.).grow(1.).min_height(240.)
                .clip(true).radius(12.).background(Color::Literal(0x05070a))
                .border(1., Color::Border).shadow(BoxShadow {
                    offset_x: 0., offset_y: 10., blur: 32., spread: 0.,
                    color: Color::Literal(0x000000), opacity: 0.32,
                }) + |cx|
            {
                if self.source.is_none() {
                    column(cx).width_percent(100.).height_percent(100.).align(Align::Center)
                        .justify(Justify::Center).gap(10.) + |cx|
                    {
                        icon(cx, &icons::CLAPPERBOARD).size(42., 42.).color(Color::Muted);
                        text(cx, "Open a video to begin").font_size(17).weight(650);
                        text(cx, "Press Ctrl/⌘ O or choose a local file").font_size(13).color(Color::Muted);
                        if button(cx).icon(&icons::FOLDER_OPEN).text("Open media").primary().clicked() {
                            self.open_picker();
                        }
                    };
                }
            };

            if let Some(error) = status.error.as_deref() {
                row(cx).width_percent(100.).padding_x(10.).padding_y(7.).gap(8.)
                    .radius(7.).background(Color::Literal(0x34181d)).border(1., Color::Danger) + |cx|
                {
                    icon(cx, &icons::CIRCLE_ALERT).size(16., 16.).color(Color::Danger);
                    text(cx, error).width(0.).grow(1.).min_width(0.).font_size(12).color(Color::Literal(0xffb5ba));
                };
            } else if status.loading {
                row(cx).width_percent(100.).gap(8.).align(Align::Center) + |cx| {
                    icon(cx, &icons::LOADER_CIRCLE).size(15., 15.).color(Color::Accent);
                    text(cx, "Loading media…").font_size(12).color(Color::Muted);
                };
            }

            let mut position = status.position.clamp(0., status.duration.max(0.001));
            let seek = slider(cx, "Playback position", &mut position, 0.0..=status.duration.max(0.001))
                .width_percent(100.).disabled(self.source.is_none());
            if seek.changed() {
                let _ = self.player.seek(position);
            }

            row(cx).width_percent(100.).height(38.).gap(8.).align(Align::Center) + |cx| {
                if button(cx).icon(&icons::ROTATE_CCW).aria_label("Back 10 seconds").ghost()
                    .width(34.).height(32.).disabled(self.source.is_none()).clicked()
                {
                    self.seek_relative(&status, -10.);
                }
                if button(cx)
                    .icon(if status.paused || status.ended { &icons::PLAY } else { &icons::PAUSE })
                    .aria_label(if status.paused || status.ended { "Play" } else { "Pause" })
                    .primary().width(42.).height(34.).disabled(self.source.is_none()).clicked()
                {
                    self.toggle_pause(&status);
                }
                if button(cx).icon(&icons::ROTATE_CW).aria_label("Forward 10 seconds").ghost()
                    .width(34.).height(32.).disabled(self.source.is_none()).clicked()
                {
                    self.seek_relative(&status, 10.);
                }
                text!(cx, "{} / {}", format_time(status.position), format_time(status.duration))
                    .font_size(12).color(Color::Muted);
                if let Some(hwdec) = status.hwdec.as_deref() {
                    text!(cx, "{}", hwdec).font_size(11).color(Color::Success);
                }
                row(cx).width(0.).grow(1.) + |_cx| {};
                if button(cx)
                    .icon(if self.muted || status.volume <= 0.001 { &icons::VOLUME_X } else { &icons::VOLUME_2 })
                    .aria_label(if self.muted { "Unmute" } else { "Mute" }).ghost()
                    .width(34.).height(32.).clicked()
                {
                    self.toggle_mute(&status);
                }
                let mut volume = status.volume.clamp(0., 1.);
                if slider(cx, "Volume", &mut volume, 0.0..=1.0).width(96.).step(0.01).changed() {
                    self.muted = volume <= 0.001;
                    if volume > 0.001 { self.volume_before_mute = volume; }
                    let _ = self.player.volume(volume);
                }
                if button(cx).icon(&icons::MAXIMIZE).aria_label("Toggle fullscreen").ghost()
                    .width(34.).height(32.).clicked()
                {
                    self.actions.push_back(HostAction::Window(WindowCommand::ToggleFullscreen));
                }
            };
        };
    }
}

fn display_title(source: &str) -> String {
    let trimmed = source.trim_end_matches('/');
    Path::new(trimmed)
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .unwrap_or(trimmed)
        .to_owned()
}

fn format_time(seconds: f64) -> String {
    if !seconds.is_finite() || seconds < 0. {
        return "00:00".into();
    }
    let seconds = seconds.round() as u64;
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    let seconds = seconds % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}

fn main() -> Result<(), Error> {
    // The libmpv GPU surface currently shares a native GL texture with wgpu.
    // Respect an explicit override so backend failures remain diagnosable.
    if std::env::var_os("WGPU_BACKEND").is_none() {
        // SAFETY: this is the first operation in main, before Plico/libmpv can
        // create threads or read the process environment.
        unsafe { std::env::set_var("WGPU_BACKEND", "gl") };
    }
    let args = Args::parse();
    let (player, surface) = GpuPlayer::with_options(PlayerOptions {
        width: 1280,
        height: 720,
        muted: args.muted,
        ..Default::default()
    })
    .map_err(|source| Error::Player { source })?;
    let mut view = PlayerView {
        player,
        source: None,
        title: "No media selected".into(),
        muted: args.muted,
        volume_before_mute: 1.,
        status_key: StatusKey::default(),
        actions: VecDeque::new(),
    };
    if let Some(input) = args.input {
        view.load(input);
    }
    plico_desktop::run_source_with_options(
        SurfaceSource::new(view, surface, "video"),
        WindowOptions::new()
            .title("Plico Player")
            .initial_inner_size(960, 620)
            .min_inner_size(640, 440)
            .centered(true),
    )
    .map_err(|source| Error::Window { source })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_short_and_long_times() {
        assert_eq!(format_time(65.), "01:05");
        assert_eq!(format_time(3661.), "1:01:01");
    }

    #[test]
    fn extracts_local_and_url_titles() {
        assert_eq!(display_title("/tmp/movie.mp4"), "movie.mp4");
        assert_eq!(
            display_title("https://example.test/media/clip.webm"),
            "clip.webm"
        );
    }
}
