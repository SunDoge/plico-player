use crate::icons::*;
use plico::SvgAsset;
use plico_tree::widgets::Button;

use super::*;

mod timing;
pub(super) use timing::ClockMode;

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct Volume {
    level: u8,
    muted: bool,
    #[serde(default = "default_limit")]
    limit: u8,
}

fn default_limit() -> u8 {
    100
}

impl Default for Volume {
    fn default() -> Self {
        Self {
            level: 100,
            muted: false,
            limit: default_limit(),
        }
    }
}

impl Volume {
    pub(super) const LIMITS: [(u8, &'static str); 3] =
        [(100, "100%"), (150, "150%"), (200, "200%")];

    pub(super) fn limit(self) -> u8 {
        self.limit
    }

    pub(super) fn set_limit(&mut self, limit: u8) {
        self.limit = if Self::LIMITS.iter().any(|&(n, _)| n == limit) {
            limit
        } else {
            default_limit()
        };
        self.level = self.level.min(self.limit);
    }

    pub(super) fn validated(mut self) -> Self {
        self.set_limit(self.limit);
        self.muted |= self.level == 0;
        self
    }

    pub(super) fn mute_label(self) -> &'static str {
        if self.muted { "Unmute" } else { "Mute" }
    }
    pub(super) fn level(self) -> u8 {
        if self.muted { 0 } else { self.level }
    }

    pub(super) fn gain(self) -> f32 {
        f32::from(self.level()) / 100.
    }

    pub(super) fn toggle(&mut self) {
        self.muted = !self.muted;
        if self.level == 0 {
            self.level = 5;
        }
    }

    pub(super) fn set(&mut self, level: u8) {
        // M restores the last audible level. Relative changes use the
        // effective level so volume-down while muted cannot unmute.
        self.muted = level == 0;
        if !self.muted {
            self.level = level.min(self.limit);
        }
    }

    pub(super) fn step(self, up: bool) -> u8 {
        self.adjusted(if up { 5 } else { -5 })
    }

    pub(super) fn adjusted(self, delta: i16) -> u8 {
        i16::from(self.level())
            .saturating_add(delta)
            .clamp(0, self.limit.into()) as u8
    }
}

pub(super) fn loop_tool(
    state: &Snapshot,
    range: Option<(Duration, Duration)>,
) -> Option<VideoTool> {
    let (a, b) = range?;
    state
        .seekable
        .then_some(if state.region == crate::playback::Loop::Range(a, b) {
            VideoTool::ClearLoop
        } else {
            VideoTool::LoopRange(a, b)
        })
}

#[component]
pub(super) fn loop_button(
    ui: &mut Ui<'_>,
    tool: Option<VideoTool>,
    labels: [&'static str; 2],
) -> Option<Action> {
    let active = matches!(tool, Some(VideoTool::ClearLoop));
    let button = icon_button(labels[usize::from(active)], &REPEAT).disabled(tool.is_none());
    let button = if active { button.primary() } else { button };
    if button.show(ui).clicked() {
        tool.map(Action::Tool)
    } else {
        None
    }
}

pub(super) fn icon_button(label: &'static str, icon: &SvgAsset) -> Button<'static> {
    button("")
        .icon(icon)
        .aria_label(label)
        .tooltip(label)
        .ghost()
        .icon_size(17.)
        .width(34.)
        .min_width(34.)
        .height(34.)
        .min_height(34.)
        .padding(4.)
        .radius(8.)
        .shrink(0.)
}

// Paint beneath the controls so the lens samples only the movie.
// Keep the container unclipped for focus rings and timeline previews.
#[component]
pub(super) fn control_surface(ui: &mut Ui<'_>, radius: f32, enabled: bool) {
    let material = LiquidGlass {
        enabled,
        frost: 0.82,
        tint: Color::Literal(0x101118),
        tint_opacity: 0.55,
        refraction: 0.68,
        bevel: 12.,
        rim: 0.40,
        saturation: 0.85,
        fallback: Color::Surface,
        interactive: false,
        ..LiquidGlass::regular()
    };
    if glass_surface(ui, material, radius, 1.).is_err() {
        box_()
            .absolute(0., 0.)
            .size_full()
            .radius(radius)
            .background(Color::Surface)
            .show(ui);
    }
}

impl PlayerView {
    pub(super) fn relative_seek(
        &mut self,
        state: &Snapshot,
        forward: bool,
        now: Duration,
    ) -> Option<Action> {
        let duration = state.duration.filter(|_| state.seekable)?;
        let current = self.timeline_position(state);
        let step = Duration::from_secs(self.settings.seek_seconds.into());
        let position = if forward {
            current.saturating_add(step).min(duration)
        } else {
            current.saturating_sub(step)
        };
        self.notify(
            now,
            format!("{} / {}", clock_text(position), clock_text(duration)),
        );
        Some(Action::Seek { position, now })
    }

    #[component]
    fn transport(&mut self, ui: &mut Ui<'_>, state: &Snapshot) {
        let can_play = !matches!(state.state, State::Loading | State::Failed);
        let (label, icon) = if state.state == State::Ended {
            ("Replay", &ROTATE_CCW)
        } else if state.wants_playback {
            ("Pause", &PAUSE)
        } else {
            ("Play", &PLAY)
        };
        let skip = self.list.files.len() > 1 && ui.viewport_width() >= 660.;
        row()
            .align(Align::Center)
            .gap(4.)
            .shrink(0.)
            .show(ui, |ui| {
                if skip {
                    self.skip_button(ui, false);
                }
                self.seek_button(ui, state, false);
                if icon_button(label, icon)
                    .primary()
                    .tooltip(format!(
                        "Play or pause ({})",
                        self.keymap.label(shortcuts::Command::Toggle)
                    ))
                    .width(40.)
                    .height(40.)
                    .radius(20.)
                    .icon_size(20.)
                    .disabled(!can_play)
                    .show(ui)
                    .clicked()
                {
                    self.pending = Some(Action::Toggle);
                }
                self.seek_button(ui, state, true);
                if skip {
                    self.skip_button(ui, true);
                }
            });
    }

    #[component]
    fn seek_button(&mut self, ui: &mut Ui<'_>, state: &Snapshot, forward: bool) {
        let (label, icon) = if forward {
            ("Seek forward", &FAST_FORWARD)
        } else {
            ("Seek backward", &REWIND)
        };
        if icon_button(label, icon)
            .key(forward)
            .tooltip(format!("{label} {} s", self.settings.seek_seconds))
            .disabled(!jump::available(state))
            .show(ui)
            .clicked()
        {
            self.pending = self.relative_seek(state, forward, ui.now());
        }
    }

    #[component]
    fn skip_button(&mut self, ui: &mut Ui<'_>, forward: bool) {
        let (label, icon) = if forward {
            ("Next", &SKIP_FORWARD)
        } else {
            ("Previous", &SKIP_BACK)
        };
        if icon_button(label, icon)
            .key(("skip", forward))
            .disabled(!self.list.can_step(forward))
            .show(ui)
            .clicked()
        {
            self.pending = Some(Action::Skip(forward));
        }
    }

    #[component]
    fn sound(&mut self, ui: &mut Ui<'_>, snapshot: &Snapshot) {
        let width = ui.viewport_width();
        if let Some(action) =
            super::speed::selector(ui, snapshot.speed, if width < 640. { 76. } else { 88. })
        {
            self.pending = Some(action);
        }
        let volume = self.settings.volume;
        let icon = match volume.level() {
            0 => &VOLUME_X,
            1..=25 => &VOLUME,
            26..=60 => &VOLUME_1,
            _ => &VOLUME_2,
        };
        if icon_button(volume.mute_label(), icon)
            .tooltip(format!(
                "{} ({}) · {}%",
                volume.mute_label(),
                self.keymap.label(shortcuts::Command::Mute),
                volume.level()
            ))
            .show(ui)
            .clicked()
        {
            self.pending = Some(Action::Mute);
        }
        if width >= 640. {
            let mut level = f64::from(volume.level());
            if slider("Volume", &mut level, 0.0..=f64::from(volume.limit()))
                .step(1.)
                .width(if width < 760. { 76. } else { 100. })
                .height(32.)
                .show(ui)
                .changed()
            {
                self.pending = Some(Action::Volume(level.round() as u8));
            }
        }
    }

    #[component]
    pub(super) fn controls(&mut self, ui: &mut Ui<'_>, state: &Snapshot) {
        // Equal side columns keep the transport centered as the clock grows.
        row()
            .width_full()
            .height(40.)
            .shrink(0.)
            .align(Align::Center)
            .show(ui, |ui| {
                row()
                    .width(0.)
                    .min_width(0.)
                    .grow(1.)
                    .align(Align::Center)
                    .show(ui, |ui| self.timing(ui, state));
                self.transport(ui, state);
                row()
                    .width(0.)
                    .min_width(0.)
                    .grow(1.)
                    .gap(4.)
                    .align(Align::Center)
                    .justify(Justify::End)
                    .show(ui, |ui| self.sound(ui, state));
            });
    }

    #[component]
    pub(super) fn immersive(&mut self, ui: &mut Ui<'_>, state: &Snapshot, title: &str) {
        self.stage(ui, state);
        let [width, height] = ui.viewport_size();
        let pointer = ui.pointer_position();
        let visible = state.buffering || self.controls_visible;
        let top = visible || pointer.is_some_and(|p| p.y < 64.);
        let bottom = visible || pointer.is_some_and(|p| p.y >= f64::from(height - 104.));
        let fade = Animation::tween(Duration::from_millis(160), Easing::EaseOut);
        let header = ui.animate_to(f32::from(top), fade);
        let transport = ui.animate_to(f32::from(bottom), fade);
        if top || header > 0. {
            column()
                .absolute(8., 8.)
                .width(width - 16.)
                .height(52.)
                .padding(8.)
                .track_hover()
                .opacity(header)
                .show(ui, |ui| {
                    control_surface(ui, 18., self.settings.glass_controls);
                    self.header(ui, state, title);
                });
        }
        if bottom || transport > 0. {
            let bar = (width - 16.).min(860.);
            column()
                .absolute_bottom_right((width - bar) * 0.5, 8.)
                .width(bar)
                .height(92.)
                .padding(8.)
                .track_hover()
                .opacity(transport)
                .show(ui, |ui| {
                    control_surface(ui, 24., self.settings.glass_controls);
                    self.timeline(ui, state);
                    self.controls(ui, state);
                });
        }
        if let Some(error) = self.load_error.as_ref().or(state.error.as_ref()) {
            column()
                .absolute(8., 68.)
                .width(width - 16.)
                .padding(8.)
                .radius(8.)
                .background(Color::Surface)
                .show(ui, |ui| {
                    text(error)
                        .font_size(13.)
                        .color(Color::Danger)
                        .wrap(true)
                        .show(ui);
                });
        }
    }
}

#[cfg(test)]
mod tests;
