use std::{path::PathBuf, time::Duration};

use plico::{DropData, DropFormat, KeyEvent, Modifiers, Shortcut};
use plico_platform::effect::{
    EffectCompletion, EffectId, EffectPayload, EffectQueue, EffectRequest, EffectResult,
    OpenDialogRequest,
};
use plico_tree::{fmt, prelude::*};

use crate::playback::{Picture, Playback, Snapshot, State};

const SHORT_SEEK: Duration = Duration::from_secs(5);
const SEEK_PREVIEW: Duration = Duration::from_millis(600);
const SEEK_TOLERANCE: Duration = Duration::from_millis(160);

enum Action {
    ChooseFile,
    Open(PathBuf),
    Toggle,
    Seek { position: Duration, now: Duration },
    Mute,
}

#[derive(Default)]
pub(crate) struct PlayerView {
    playback: Option<Playback>,
    initial_file: Option<PathBuf>,
    #[cfg(target_os = "linux")]
    gpu: Option<plico_wgpu::ExternalGpuContext>,
    #[cfg(target_os = "linux")]
    presenter: Option<crate::gpu::Presenter>,
    #[cfg(target_os = "linux")]
    gpu_resume: Option<(PathBuf, Duration, bool)>,
    path: Option<PathBuf>,
    load_error: Option<String>,
    muted: bool,
    scrubbing: Option<f64>,
    seek_preview: Option<(Duration, Duration)>,
    pending: Option<Action>,
    effects: EffectQueue,
    chooser: Option<EffectId>,
    refresh: bool,
    wake: Option<plico_desktop::WakeCallback>,
}

impl PlayerView {
    pub(crate) fn with_initial_file(initial_file: Option<PathBuf>) -> Self {
        Self {
            initial_file,
            ..Self::default()
        }
    }

    fn open(&mut self, path: PathBuf) {
        #[cfg(target_os = "linux")]
        {
            self.gpu_resume = None;
        }
        self.scrubbing = None;
        self.seek_preview = None;
        self.load_error = None;
        #[cfg(target_os = "linux")]
        let (presenter, remote) = self
            .gpu
            .clone()
            .zip(self.wake.clone())
            .and_then(|(gpu, wake)| crate::gpu::Presenter::new(gpu, wake))
            .unzip();
        match Playback::open(
            &path,
            self.muted,
            self.wake.clone(),
            #[cfg(target_os = "linux")]
            remote,
        ) {
            Ok(playback) => {
                #[cfg(target_os = "linux")]
                {
                    self.presenter = presenter;
                }
                self.playback = Some(playback);
                self.path = Some(path);
            }
            Err(error) => self.load_error = Some(error.to_string()),
        }
    }

    fn choose_file(&mut self) {
        if self.chooser.is_none() {
            let id = self
                .effects
                .push(EffectPayload::DialogOpen(OpenDialogRequest {
                    title: Some("Open video".into()),
                    ..Default::default()
                }));
            self.chooser = Some(id);
        }
    }

    fn apply(&mut self, action: Action) -> bool {
        match action {
            Action::ChooseFile => self.choose_file(),
            Action::Open(path) => self.open(path),
            Action::Toggle => {
                if let Some(playback) = &self.playback {
                    playback.toggle();
                }
            }
            Action::Seek { position, now } => {
                if let Some(playback) = &self.playback {
                    self.seek_preview = Some((position, now + SEEK_PREVIEW));
                    playback.seek(position);
                }
            }
            Action::Mute => {
                self.muted = !self.muted;
                if let Some(playback) = &self.playback {
                    playback.set_muted(self.muted);
                }
            }
        }
        true
    }

    fn timeline_position(&self, state: &Snapshot) -> Duration {
        if let Some(position) = self.scrubbing {
            Duration::from_secs_f64(position)
        } else if let Some((target, _)) = self.seek_preview {
            target
        } else {
            state.position
        }
    }

    #[component]
    fn timeline(&mut self, ui: &mut Ui<'_>, state: &Snapshot) {
        let duration = state.duration.unwrap_or_default().as_secs_f64();
        let can_seek = state.seekable && duration > 0. && state.state != State::Failed;
        let now = ui.now();
        if let Some((target, deadline)) = self.seek_preview {
            if !can_seek || now >= deadline || state.position.abs_diff(target) < SEEK_TOLERANCE {
                self.seek_preview = None;
            } else {
                ui.request_rebuild_at(deadline);
            }
        }
        let mut position = self.timeline_position(state).as_secs_f64().min(duration);
        let response = slider("Playback position", &mut position, 0.0..=duration.max(0.01))
            .width_full()
            .height(36.)
            .step(0.01)
            .retain_value_while_pressed()
            .disabled(!can_seek)
            .show(ui);
        if !can_seek {
            self.scrubbing = None;
        } else if response.pressed() {
            if response.changed() {
                self.scrubbing = Some(position);
            }
        } else if response.changed() || self.scrubbing.take().is_some() {
            self.scrubbing = None;
            self.pending = Some(Action::Seek {
                position: Duration::from_secs_f64(position),
                now,
            });
        }
    }

    #[component]
    fn controls(&mut self, ui: &mut Ui<'_>, snapshot: &Snapshot) {
        let can_play = self.playback.is_some() && snapshot.state != State::Failed;
        let playing = snapshot.wants_playback && snapshot.state != State::Ended;
        let play_label = if playing { "Pause" } else { "Play" };
        let mute_label = if self.muted { "Unmute" } else { "Mute" };
        let elapsed = self.timeline_position(snapshot);
        let duration = snapshot.duration.map_or_else(|| "–:––".into(), clock_text);
        row()
            .width_full()
            .height(44.)
            .gap(8.)
            .align(Align::Center)
            .show(ui, |ui| {
                if button(play_label)
                    .width(82.)
                    .height(44.)
                    .disabled(!can_play)
                    .show(ui)
                    .clicked()
                {
                    self.pending = Some(Action::Toggle);
                }
                if button(mute_label)
                    .width(82.)
                    .height(44.)
                    .disabled(!can_play)
                    .show(ui)
                    .clicked()
                {
                    self.pending = Some(Action::Mute);
                }
                row().grow(1.).show(ui, |_| {});
                fmt!("{} / {}", clock_text(elapsed), duration)
                    .font_size(13.)
                    .color(Color::Muted)
                    .show(ui);
            });
    }

    #[component]
    fn stage(&mut self, ui: &mut Ui<'_>, state: &Snapshot) {
        let stage = column()
            .width_full()
            .grow(1.)
            .background(Color::Literal(0x08090c))
            .radius(12.)
            .clip(true)
            .align(Align::Center)
            .justify(Justify::Center);
        let error = match state.state {
            State::Failed => Some(state.error.as_deref().unwrap_or("Playback failed.")),
            _ if self.playback.is_none() => self.load_error.as_deref(),
            _ => None,
        };
        stage.show(ui, |ui| {
            if let Some(error) = error {
                column()
                    .width_full()
                    .padding(24.)
                    .gap(6.)
                    .align(Align::Center)
                    .show(ui, |ui| {
                        text("Could not play this file").font_size(20.).show(ui);
                        text(error)
                            .font_size(13.)
                            .color(Color::Muted)
                            .wrap(true)
                            .show(ui);
                    });
            } else if let Some(frame) = &state.frame {
                match frame {
                    Picture::Bitmap(frame) => bitmap(frame)
                        .size_full()
                        .fit(plico::ImageFit::Contain)
                        .aria_label("Video")
                        .show(ui),
                    #[cfg(target_os = "linux")]
                    Picture::External(frame) => {
                        plico_tree::widgets::external_surface(frame.clone(), "Video")
                            .size_full()
                            .show(ui)
                    }
                };
            } else if self.playback.is_some() {
                text("Loading video…").color(Color::Muted).show(ui);
            } else {
                column().align(Align::Center).gap(12.).show(ui, |ui| {
                    text("Open a video").font_size(24.).weight(600).show(ui);
                    text("Drop a local video here to play it.")
                        .font_size(14.)
                        .color(Color::Muted)
                        .show(ui);
                    if button("Open File…")
                        .height(44.)
                        .disabled(self.chooser.is_some())
                        .show(ui)
                        .clicked()
                    {
                        self.pending = Some(Action::ChooseFile);
                    }
                });
            }
        });
    }
}

impl TreeView for PlayerView {
    fn theme(&self) -> Theme {
        Theme::dark()
    }

    #[component]
    fn show(&mut self, ui: &mut Ui<'_>) {
        let state = self
            .playback
            .as_ref()
            .map_or_else(Snapshot::default, Playback::snapshot);
        let title = self
            .path
            .as_ref()
            .and_then(|path| path.file_name())
            .map_or_else(
                || "Plico Player".into(),
                |name| name.to_string_lossy().into_owned(),
            );
        native_drop_target(&[DropFormat::UriList], &[])
            .size_full()
            .padding(16.)
            .gap(8.)
            .background(Color::Surface)
            .show(ui, |ui, response| {
                if let Some(path) = response
                    .dropped
                    .iter()
                    .flat_map(|drop| &drop.data)
                    .find_map(local_path)
                {
                    self.pending = Some(Action::Open(path));
                }
                row()
                    .width_full()
                    .height(44.)
                    .gap(12.)
                    .align(Align::Center)
                    .show(ui, |ui| {
                        text(&title)
                            .font_size(16.)
                            .weight(600)
                            .ellipsis(true)
                            .grow(1.)
                            .show(ui);
                        if self.playback.is_some()
                            && let State::Loading = state.state
                        {
                            text("Loading…").font_size(13.).color(Color::Muted).show(ui);
                        }
                        if button("Open…")
                            .height(44.)
                            .disabled(self.chooser.is_some())
                            .show(ui)
                            .clicked()
                        {
                            self.pending = Some(Action::ChooseFile);
                        }
                    });
                self.stage(ui, &state);
                let recoverable_error = if state.state == State::Failed {
                    None
                } else {
                    state.error.as_ref()
                };
                if self.playback.is_some()
                    && let Some(error) = self.load_error.as_ref().or(recoverable_error)
                {
                    text(error)
                        .font_size(13.)
                        .color(Color::Danger)
                        .ellipsis(true)
                        .show(ui);
                }
                self.timeline(ui, &state);
                self.controls(ui, &state);
            });
    }

    fn commit_declaration(&mut self) -> bool {
        self.pending.take().is_some_and(|action| self.apply(action))
    }

    fn discard_declaration(&mut self) {
        self.pending = None;
    }

    fn on_unhandled_key(&mut self, key: &KeyEvent, now: Duration) -> bool {
        if Shortcut::primary("o").matches(key) {
            return self.apply(Action::ChooseFile);
        }
        let Some(playback) = &self.playback else {
            return false;
        };
        let plain = |name| Shortcut::new(name, Modifiers::empty()).matches(key);
        let state = playback.snapshot();
        if state.state == State::Failed {
            return false;
        }
        if plain("Space") || plain(" ") {
            return self.apply(Action::Toggle);
        }
        if plain("m") {
            return self.apply(Action::Mute);
        }
        if let Some(duration) = state.duration.filter(|_| state.seekable) {
            let current = self.timeline_position(&state);
            let position = if Shortcut::new("ArrowLeft", Modifiers::empty())
                .repeating()
                .matches(key)
            {
                current.saturating_sub(SHORT_SEEK)
            } else if Shortcut::new("ArrowRight", Modifiers::empty())
                .repeating()
                .matches(key)
            {
                current.saturating_add(SHORT_SEEK).min(duration)
            } else {
                return false;
            };
            return self.apply(Action::Seek { position, now });
        }
        false
    }

    fn take_effect(&mut self) -> Option<EffectRequest> {
        self.effects.pop()
    }

    fn set_wake_callback(&mut self, wake: plico_desktop::WakeCallback) {
        if let Some(playback) = &self.playback {
            playback.set_wake_callback(wake.clone());
        }
        self.wake = Some(wake);
    }

    fn set_gpu_context(&mut self, context: Option<&plico_renderer::source::GpuContext>) {
        #[cfg(target_os = "linux")]
        {
            let gpu = context
                .and_then(|ctx| ctx.downcast_ref::<plico_wgpu::ExternalGpuContext>())
                .cloned();
            let changed =
                self.gpu.as_ref().map(|gpu| &gpu.device) != gpu.as_ref().map(|gpu| &gpu.device);
            self.gpu = gpu;
            if changed
                && self.presenter.take().is_some()
                && let Some(path) = self.path.clone()
                && let Some(playback) = self.playback.take()
            {
                let state = playback.snapshot();
                drop(playback);
                self.gpu_resume = Some((path, state.position, state.wants_playback));
                self.refresh = true;
            }
            if self.gpu.is_some()
                && let Some((path, position, was_playing)) = self.gpu_resume.take()
            {
                self.open(path);
                if let Some(playback) = &self.playback {
                    if !position.is_zero() {
                        playback.seek(position);
                    }
                    if !was_playing {
                        playback.toggle();
                    }
                }
                self.refresh = true;
            }
        }
        #[cfg(not(target_os = "linux"))]
        let _ = context;
        if let Some(path) = self.initial_file.take() {
            self.open(path);
            self.refresh = true;
        }
    }

    fn poll_updates(&mut self) -> bool {
        #[cfg(target_os = "linux")]
        if let Some(presenter) = &mut self.presenter {
            presenter.poll();
        }
        std::mem::take(&mut self.refresh)
            | self.playback.as_ref().is_some_and(Playback::take_update)
    }

    fn complete_effect(&mut self, completion: EffectCompletion) {
        if self.chooser != Some(completion.id) {
            return;
        }
        self.chooser = None;
        self.refresh = true;
        match completion.result {
            EffectResult::DialogPaths(Some(paths)) => {
                if let Some(path) = paths.into_iter().next() {
                    self.open(path.into());
                }
            }
            EffectResult::Error { message, .. } => self.load_error = Some(message),
            _ => {}
        }
    }
}

fn local_path(data: &DropData) -> Option<PathBuf> {
    let DropData::Uris(uris) = data else {
        return None;
    };
    uris.iter()
        .find_map(|uri| url::Url::parse(uri).ok()?.to_file_path().ok())
}

fn clock_text(position: Duration) -> String {
    let seconds = position.as_secs();
    let hours = seconds / 3600;
    let minutes = seconds / 60 % 60;
    let seconds = seconds % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelling_the_chooser_rebuilds_and_allows_another_request() {
        let mut view = PlayerView::default();
        view.choose_file();
        let request = view.take_effect().unwrap();

        view.choose_file();
        assert!(view.take_effect().is_none());

        view.complete_effect(EffectCompletion {
            id: request.id,
            op: request.payload.op(),
            result: EffectResult::DialogPaths(None),
        });

        assert!(view.poll_updates());
        assert!(view.playback.is_none());
        view.choose_file();
        assert_ne!(view.take_effect().unwrap().id, request.id);
    }
}
