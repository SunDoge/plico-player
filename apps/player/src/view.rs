use crate::subtitles::Lane;
use std::{path::PathBuf, time::Duration};

use plico::{DropData, DropFormat, KeyEvent, Modifiers, Shortcut};
use plico_platform::effect::{
    DialogFilter, EffectCompletion, EffectId, EffectPayload, EffectQueue, EffectRequest,
    EffectResult, OpenDialogRequest, PickDirectoryRequest, SaveDialogRequest,
};
use plico_tree::{fmt, prelude::*};

use plico_platform::window::WindowCommand;

mod bookmarks;
mod capture;
mod chapters;
mod choice;
mod controls;
mod danmaku;
mod toolbar;
use choice::choice;
mod equalizer;
mod gestures;
mod info;
mod jump;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) mod launch;
mod location;
#[cfg(target_os = "linux")]
mod mpris;
mod music;
#[cfg(any(target_os = "macos", test))]
mod now_playing;
mod outputs;
mod pip;
mod playlist;
mod preview;
mod recent;
mod search;
mod settings;
mod shortcuts;
mod sidebar;
mod sizing;
use sizing::SizeMode;
mod sleep;
mod speed;
mod stream;
mod styled;
mod tracks;
mod transcript;
mod url_dialog;
mod video;
mod visibility;

use crate::playback::{Navigation, Picture, Playback, Snapshot, Speed, State, VideoTool};

const SEEK_PREVIEW: Duration = Duration::from_millis(600);
const SEEK_TOLERANCE: Duration = Duration::from_millis(160);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Panel {
    Danmaku,
    Chapters,
    Bookmarks,
    Equalizer,
    Settings,
    Playlist,
    Recent,
    Video,
    Tracks,
    Transcript,
    Info,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Picker {
    Locate,
    ScreenshotFolder,
    Danmaku,
    Clipboard,
    Open,
    Append,
    Folder,
    AppendFolder,
    SaveList,
    Subtitle(Lane),
    Audio,
}

impl Picker {
    fn title(self) -> Option<String> {
        let title = match self {
            Self::Danmaku => "Load Bilibili danmaku",
            Self::Locate => "Locate this media file",
            Self::Open => "Open media files or playlists",
            Self::Append => "Add to playlist",
            Self::Subtitle(Lane::Primary) => "Load subtitles",
            Self::Subtitle(Lane::Secondary) => "Load secondary subtitles",
            Self::Audio => "Load external audio",
            Self::ScreenshotFolder => "Choose screenshot folder",
            Self::Folder => "Open folder",
            Self::AppendFolder => "Add folder to playlist",
            Self::SaveList => "Save playlist",
            Self::Clipboard => return None,
        };
        Some(title.into())
    }

    fn request(self, has_files: bool) -> Option<EffectPayload> {
        let title = self.title();
        Some(match self {
            Self::Folder | Self::AppendFolder | Self::ScreenshotFolder => {
                EffectPayload::DialogPickDirectory(PickDirectoryRequest {
                    title,
                    ..Default::default()
                })
            }
            Self::SaveList if !has_files => return None,
            Self::SaveList => EffectPayload::DialogSave(SaveDialogRequest {
                title,
                default_name: Some("Playlist.m3u8".into()),
                filters: vec![DialogFilter {
                    name: "UTF-8 Playlist".into(),
                    extensions: vec!["m3u8".into(), "m3u".into()],
                }],
                ..Default::default()
            }),
            Self::Clipboard => EffectPayload::ClipboardRead,
            Self::Locate
            | Self::Open
            | Self::Append
            | Self::Subtitle(_)
            | Self::Audio
            | Self::Danmaku => EffectPayload::DialogOpen(OpenDialogRequest {
                title,
                multiple: matches!(self, Self::Open | Self::Append),
                filters: if self == Self::Locate {
                    vec![DialogFilter {
                        name: "Video and audio".into(),
                        extensions: playlist::media_extensions(),
                    }]
                } else if self == Self::Danmaku {
                    vec![DialogFilter {
                        name: "Bilibili XML".into(),
                        extensions: vec!["xml".into()],
                    }]
                } else if self == Self::Audio {
                    vec![DialogFilter {
                        name: "Audio".into(),
                        extensions: crate::ffmpeg::AUDIO_EXTENSIONS
                            .iter()
                            .copied()
                            .map(String::from)
                            .collect(),
                    }]
                } else if matches!(self, Self::Subtitle(_)) {
                    vec![DialogFilter {
                        name: "Subtitles".into(),
                        extensions: crate::ffmpeg::SUBTITLE_EXTENSIONS.map(String::from).into(),
                    }]
                } else {
                    vec![]
                },
                ..Default::default()
            }),
        })
    }
}

enum Action {
    Sleep(sleep::Mode),
    Shortcuts,
    UpdateKeys(shortcuts::Keymap),
    Cycle(crate::playback::TrackCycle),
    Retrace(bool),
    Bookmark(Duration),
    Url,
    ResolvePage(PathBuf),
    RefreshPage,
    ReplaceStream(PathBuf, playlist::WebEntry),
    SubtitleUrl(Lane),
    FetchSubtitle(PathBuf),
    CancelStream,
    RetryPlayback,
    Jump,
    EditLoop,
    CopyTime,
    CopySubtitle(String, Duration),
    Output(crate::audio::OutputId),
    StartupOutput(crate::audio::OutputId),
    RefreshOutputs,
    Settings(settings::Settings),
    Capture,
    CaptureSubtitles,
    QuickCapture(bool),
    ClearScreenshotFolder,
    CopyFrame(bool),
    SaveSubtitles(transcript::Srt),
    SaveAss(
        std::sync::Arc<crate::ffmpeg::AssScript>,
        crate::subtitles::Timing,
    ),
    SaveOriginal(std::sync::Arc<tempfile::TempPath>),
    Tool(VideoTool),
    Navigate(Navigation),
    ToggleDanmaku,
    DanmakuChanged,
    RemoveDanmaku,
    SaveDanmaku(danmaku::Format),
    Choose(Picker),
    Open(Vec<PathBuf>),
    OpenRecent(PathBuf),
    File(location::Operation, PathBuf),
    WebMedia(PathBuf, playlist::WebEntry, bool),
    Append(Vec<PathBuf>),
    ReviewList(bool),
    Select(usize),
    SelectAt(usize, Duration),
    Edit(usize, playlist::Edit),
    Arrange(playlist::Arrange),
    Bulk(playlist::Bulk),
    Repeat,
    Shuffle,
    Skip(bool),
    ClearHistory,
    Forget(PathBuf),
    ToggleHistory,
    Panel(Panel),
    VideoTrack(i32),
    Audio(Option<i32>),
    Subtitle(Lane, Option<usize>),
    SwapSubtitles,
    ReloadSubtitle(Lane, u64),
    Charset(Lane, usize, crate::subtitles::Charset),
    Browse(Lane),
    StepCue(bool),
    CaptionStyle(tracks::Styles),
    QueueLanguages(tracks::QueueLanguages),
    Visibility(visibility::Visibility),
    Delay(Lane, Option<i32>),
    SyncSubtitle {
        lane: Lane,
        revision: u64,
        timing: crate::subtitles::Timing,
    },
    AudioDelay(Option<i32>),
    Pip,
    Fullscreen,
    AlwaysOnTop,
    Maximize,
    Resize(SizeMode),
    Volume(u8),
    Speed(Speed),
    CustomSpeed,
    Toggle,
    SetPlaying(bool),
    Stop,
    Seek {
        position: Duration,
        now: Duration,
    },
    Mute,
}

#[derive(Default)]
pub(crate) struct PlayerView {
    playback: Option<Playback>,
    outputs: outputs::Outputs,
    output: crate::audio::OutputId,
    #[cfg(target_os = "linux")]
    media_session: mpris::Session,
    #[cfg(target_os = "macos")]
    media_session: now_playing::Session,
    render_context: crate::native::RenderContext,
    stopping: Vec<std::thread::JoinHandle<()>>,
    list: playlist::Playlist,
    panel: Option<Panel>,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    launcher: Option<launch::Launcher>,
    initial_open: bool,
    suppress_playlist_save: bool,
    sleep: sleep::Timer,
    hold_end: bool,
    auto_skips_left: usize,
    queue_task: Option<playlist::jobs::Task>,
    list_review: Option<playlist::review::Review>,
    series_scan: Option<playlist::series::Scan>,
    history: crate::history::History,
    bookmarks: bookmarks::Bookmarks,
    checkpoint: Option<std::time::Instant>,
    pip: pip::Link,
    visibility: visibility::Visibility,
    sizing: sizing::WindowSizing,
    requested_size: Option<SizeMode>,
    opening_window: sizing::OnOpen,
    fullscreen: bool,
    always_on_top: bool,
    controls_visible: bool,
    hidden: bool,
    pending_hidden: Option<bool>,
    fast_forward: Option<Speed>,
    pending_fast_forward: Option<Speed>,
    jump: Option<jump::Dialog>,
    speed_input: Option<String>,
    url: Option<url_dialog::Dialog>,
    shortcut_search: Option<String>,
    keymap: shortcuts::Keymap,
    key_editor: Option<shortcuts::Editor>,
    key_store: Option<plico_platform::preferences::Preferences>,
    feedback: Option<crate::playback::Feedback>,
    notice: Option<(Duration, String)>,
    input_epoch: u64,
    #[cfg(target_os = "linux")]
    gpu: Option<plico_wgpu::ExternalGpuContext>,
    #[cfg(target_os = "linux")]
    shader_cache: crate::gpu::Cache,
    #[cfg(target_os = "linux")]
    presenter: Option<crate::gpu::Presenter>,
    #[cfg(target_os = "linux")]
    gpu_resume: Option<(PathBuf, Duration, bool)>,
    path: Option<PathBuf>,
    load_error: Option<String>,
    settings: settings::Settings,
    eq_presets: equalizer::Presets,
    preferences: Option<crate::preferences::Writer<settings::Settings>>,
    thumbnails: preview::Thumbnails,
    transcript: transcript::Transcript,
    scrubbing: Option<f64>,
    seek_preview: Option<(Duration, Duration)>,
    pending: Option<Action>,
    effects: EffectQueue,
    chooser: Option<(EffectId, Picker)>,
    danmaku: danmaku::Danmaku,
    capture: capture::Capture,
    location: location::Location,
    refresh: bool,
    wake: Option<plico_desktop::WakeCallback>,
}

impl Drop for PlayerView {
    fn drop(&mut self) {
        self.pip.wake();
        self.stop();
        self.save_playlist_session();
        self.url = None;
        self.finish_playlist();
        // Native decoder teardown must finish before the process unloads its libraries.
        for worker in self.stopping.drain(..) {
            let _ = worker.join();
        }
    }
}

impl PlayerView {
    fn remember(&mut self, snapshot: &Snapshot) {
        if let (Some(path), Some(duration)) = (&self.path, snapshot.duration)
            && (snapshot.frame.is_some() || snapshot.music())
            && snapshot.state != State::Failed
        {
            self.history.remember(
                path,
                snapshot.position,
                duration,
                snapshot.state == State::Ended,
            );
        }
    }

    fn stop(&mut self) {
        self.auto_skips_left = 0;
        self.opening_window = sizing::OnOpen::Keep;
        self.requested_size = None;
        self.fast_forward = None;
        self.pending_fast_forward = None;
        self.danmaku.cancel();
        if self
            .url
            .as_ref()
            .is_some_and(url_dialog::Dialog::session_bound)
        {
            self.url = None;
        }
        self.clear_transcript();
        if matches!(
            self.chooser,
            Some((
                _,
                Picker::Locate | Picker::Subtitle(_) | Picker::Audio | Picker::Danmaku
            ))
        ) {
            self.chooser = None;
        }
        self.stopping.extend(self.thumbnails.stop());
        // Release pending synchronous GPU requests before waiting for the worker.
        #[cfg(target_os = "linux")]
        drop(self.presenter.take());
        if let Some(playback) = self.playback.take() {
            let snapshot = playback.snapshot();
            #[cfg(feature = "profiling")]
            if snapshot.frame.is_some() {
                eprintln!(
                    "Plico Player: video rendered={} skipped_late={}",
                    snapshot.video_stats.rendered, snapshot.video_stats.skipped
                );
            }
            self.output = snapshot.output.clone();
            self.remember(&snapshot);
            self.stopping.retain(|worker| !worker.is_finished());
            self.stopping.push(playback.stop());
        }
    }

    pub(crate) fn with_files(files: Vec<PathBuf>) -> Self {
        let mut view = Self::default();
        view.initial_open = !files.is_empty();
        view.list.files = files;
        view
    }

    fn select(&mut self, index: usize) {
        self.select_at(index, None);
    }

    fn select_at(&mut self, index: usize, at: Option<Duration>) {
        if let Some(path) = self.list.files.get(index).cloned() {
            self.initial_open = false;
            self.list.choose(index);
            self.open(path, at.map(|position| (position, true)));
            // An explicit start skips History::begin. Release any suppression
            // only after stop() has checkpointed the outgoing item.
            if at.is_some() {
                self.history.start_recording();
            }
        }
    }

    fn open(&mut self, path: PathBuf, restore: Option<(Duration, bool)>) {
        let (position, playing) = restore.map_or((None, true), |(at, play)| (Some(at), play));
        self.open_session(path, position, playing, None);
    }

    fn open_session(
        &mut self,
        path: PathBuf,
        position: Option<Duration>,
        playing: bool,
        retry: Option<std::sync::Arc<crate::playback::Retry>>,
    ) {
        let new_item = retry.is_none() && self.path.as_ref() != Some(&path);
        if new_item {
            self.danmaku.clear();
            if self.panel == Some(Panel::Danmaku) {
                self.panel = None;
            }
        }
        self.stop();
        let mut languages = self.settings.languages;
        let (attachments, caption_setup, geometry, xml) = if self.list.current_matches(&path) {
            languages = self.list.languages.apply(languages);
            (
                self.list.current_subtitles().to_vec(),
                self.list.current_captions(),
                self.list.current_picture(),
                self.list.danmaku.get(&self.list.current).cloned(),
            )
        } else {
            Default::default()
        };
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        self.media_session.new_track();
        self.hidden = false;
        self.hold_end = false;
        self.pending_hidden = None;
        self.checkpoint = None;
        self.jump = None;
        self.speed_input = None;
        self.input_epoch = self.input_epoch.wrapping_add(1);
        self.feedback = None;
        self.notice = None;
        let path = if crate::media::is_url(&path) {
            path
        } else {
            std::path::absolute(&path).unwrap_or(path)
        };
        if self.panel == Some(Panel::Chapters) {
            self.panel = None;
        }
        self.bookmarks.open(&path);
        let position = position.unwrap_or_else(|| {
            let resume = self.history.begin(&path);
            if self.settings.resume {
                resume
            } else {
                Duration::ZERO
            }
        });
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
            .and_then(|(gpu, wake)| {
                crate::gpu::Presenter::new(gpu, wake, self.shader_cache.clone())
            })
            .unzip();
        let web = self
            .list
            .web
            .get(&self.list.current)
            .filter(|_| self.list.files.get(self.list.current) == Some(&path));
        if let Some(entry) = web
            && let Some(page) = entry.bili.as_deref()
        {
            self.danmaku
                .suggest(page, entry.load_danmaku, self.wake.clone());
        }
        match Playback::open(
            &path,
            crate::playback::Start {
                #[cfg(any(target_os = "linux", target_os = "macos"))]
                hardware_decode: self.settings.hardware_decode,
                #[cfg(any(target_os = "linux", target_os = "macos"))]
                keep_awake: self.settings.keep_awake,
                web_title: web.and_then(|w| w.title.clone()),
                web_audio: web.and_then(|w| w.audio.clone()),
                geometry,
                caption_setup,
                angle: self.list.current_angle(&path),
                soundtracks: self.list.current_soundtracks(&path),
                attachments,
                retry,
                output: self.output.clone(),
                render_context: self.render_context.clone(),
                languages,
                auto_subtitles: self.settings.auto_subtitles,
                gain: self.settings.volume.gain(),
                mix: self.settings.mix,
                equalizer: self.settings.equalizer,
                speed: self.settings.speed,
                position,
                paused: !playing,
            },
            self.wake.clone(),
            #[cfg(target_os = "linux")]
            remote,
        ) {
            Ok(playback) => {
                #[cfg(target_os = "linux")]
                {
                    self.presenter = presenter;
                }
                playback.set_caption_style(self.settings.caption_style);
                if self.settings.watch_subtitles {
                    playback.watch_subtitles(true);
                }
                if new_item && !self.fullscreen && !self.pip.active() {
                    self.opening_window = self.settings.on_open;
                }
                if !self.danmaku.open_attachment(xml, self.wake.clone())
                    && new_item
                    && self.settings.auto_danmaku
                {
                    self.danmaku.discover(&path, self.wake.clone());
                }
                self.playback = Some(playback);
                self.path = Some(path);
            }
            Err(error) => {
                self.playback = None;
                self.path = Some(path);
                self.load_error = Some(error.to_string());
            }
        }
    }

    fn choose_file(&mut self, picker: Picker) {
        if self.chooser.is_some() || self.queue_task.is_some() {
            return;
        }
        let Some(payload) = picker.request(!self.list.files.is_empty()) else {
            return;
        };
        let id = self.effects.push(payload);
        self.chooser = Some((id, picker));
    }

    fn apply(&mut self, action: Action) -> bool {
        let previous = self.settings;
        if matches!(
            action,
            Action::Resize(_) | Action::Fullscreen | Action::Maximize
        ) {
            self.opening_window = sizing::OnOpen::Keep;
        }
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let queue_change = matches!(
            action,
            Action::Repeat
                | Action::Shuffle
                | Action::Edit(..)
                | Action::Arrange(_)
                | Action::Bulk(_)
                | Action::WebMedia(..)
                | Action::Append(_)
                | Action::ReviewList(true)
        );
        match action {
            Action::UpdateKeys(map) => {
                if let Some(store) = &self.key_store
                    && let Err(error) = map.persist(store)
                {
                    if let Some(editor) = &mut self.key_editor {
                        editor.error = Some(error);
                    }
                    return true;
                }
                self.keymap = map;
                self.key_editor = None;
                self.refresh = true;
                if self.pip.active() {
                    self.sync_pip();
                }
            }
            Action::Sleep(mode) => self.set_timer(mode),
            Action::Shortcuts => self.shortcut_search = Some(String::new()),
            Action::Cycle(track) => {
                if let Some(playback) = &self.playback {
                    playback.cycle_track(track);
                }
            }
            Action::Url => self.url = Some(Default::default()),
            Action::SubtitleUrl(lane) => self.url = Some(url_dialog::Dialog::subtitles(lane)),
            Action::FetchSubtitle(url) => self.fetch_subtitle(url),
            Action::RefreshPage => self.refresh_page(),
            Action::ReplaceStream(path, entry) => self.replace_stream(path, entry),
            Action::ResolvePage(page) => self.resolve_page(page),
            Action::RetryPlayback => return self.retry_playback(),
            Action::CancelStream => {
                self.stop();
                self.close_pip();
                self.path = None;
                self.danmaku.clear();
                self.panel = None;
                self.load_error = None;
            }
            Action::Bookmark(now) => return self.add_bookmark(now),
            Action::CopySubtitle(text, now) => {
                if text.is_empty() {
                    self.notify(now, "No subtitle text at this position".into());
                } else {
                    self.copy_text(text, "Could not copy subtitles");
                    self.notify(now, "Subtitle text copied".into());
                }
            }
            Action::CopyTime => {
                let Some(player) = &self.playback else {
                    return false;
                };
                let time = self.timeline_position(&player.snapshot());
                self.copy_text(jump::timestamp(time), "Could not copy the playback time");
            }
            Action::Jump | Action::EditLoop => {
                let Some(playback) = &self.playback else {
                    return false;
                };
                let state = playback.snapshot();
                self.jump = jump::Dialog::new(&state, self.timeline_position(&state));
                if matches!(action, Action::EditLoop)
                    && let Some(dialog) = &mut self.jump
                {
                    dialog.edit_loop(state.region);
                }
                return self.jump.is_some();
            }
            Action::Settings(settings) => {
                self.refresh |= gestures::InputConfig::from(&self.settings) != (&settings).into();
                if self.settings.network_previews
                    && !settings.network_previews
                    && self.path.as_deref().is_some_and(crate::media::is_url)
                {
                    self.stopping.extend(self.thumbnails.stop());
                }
                if !settings.auto_series {
                    self.series_scan = None;
                }
                self.danmaku.display.opacity = settings.danmaku_opacity;
                self.settings = settings;
            }
            Action::Choose(picker) => self.choose_file(picker),
            Action::WebMedia(path, entry, append) => self.install_web(path, entry, append),
            Action::Append(files) => self.accept_files(files, true),
            Action::ReviewList(accept) => self.resolve_list(accept),
            Action::File(op, path) => self.file_action(op, path),
            Action::OpenRecent(path) => self.open_recent(path),
            Action::Open(files) => self.accept_files(files, false),
            Action::Select(index) => self.select(index),
            Action::SelectAt(index, at) => self.select_at(index, Some(at)),
            Action::Edit(index, edit) => self.edit_queue(index, edit),
            Action::Bulk(op) => self.edit_selected(op),
            Action::Arrange(order) => {
                self.series_scan = None;
                self.list.arrange(order);
            }
            Action::Forget(path) => {
                self.history.forget(&path, self.path.as_deref());
                self.clear_playlist_session();
            }
            Action::ClearHistory => {
                self.history.clear();
                self.clear_playlist_session();
            }
            Action::ToggleHistory => {
                self.history.toggle();
                if !self.history.enabled() {
                    self.clear_playlist_session();
                }
            }
            Action::Shuffle => {
                self.list.toggle_shuffle();
            }
            Action::Skip(forward) => {
                let Some(index) = self.list.step(forward) else {
                    return false;
                };
                self.select(index);
            }
            Action::Repeat => self.list.repeat = self.list.repeat.cycle(),
            Action::SaveDanmaku(format) => self.save_danmaku(format),
            Action::RemoveDanmaku => {
                self.list.danmaku.remove(&self.list.current);
                self.refresh = true;
            }
            Action::DanmakuChanged => {
                self.settings.danmaku_opacity = self.danmaku.display.opacity;
                self.refresh = true;
            }
            Action::ToggleDanmaku => {
                if !self.danmaku.toggle() {
                    self.panel = Some(Panel::Danmaku);
                }
                self.refresh = true;
            }
            Action::Panel(panel) => {
                self.bookmarks.cancel_edit();
                self.panel = (self.panel != Some(panel)).then_some(panel);
                if self.panel == Some(Panel::Transcript) {
                    self.poll_transcript();
                }
                if self.panel == Some(Panel::Tracks) {
                    self.outputs.refresh(self.wake.clone());
                }
            }
            Action::StartupOutput(id) => {
                if let Some(store) = &self.key_store {
                    self.outputs.set_startup(store, id);
                    self.refresh = true;
                }
            }
            Action::RefreshOutputs => self.outputs.refresh(self.wake.clone()),
            Action::Output(id) => {
                if let Some(playback) = &self.playback {
                    playback.output(id);
                }
            }
            Action::VideoTrack(index) => {
                if let Some(player) = &self.playback {
                    player.video(index);
                }
            }
            Action::Audio(index) => {
                if let Some(playback) = &self.playback {
                    playback.audio(index);
                }
            }
            Action::Visibility(next) => {
                self.visibility = next;
                self.refresh = true;
            }
            Action::QueueLanguages(languages) => self.list.languages = languages,
            Action::CaptionStyle(style) => self.settings.caption_style = style,
            Action::AudioDelay(delta) => {
                if let Some(playback) = &self.playback {
                    playback.adjust_audio_delay(delta);
                }
            }
            Action::Delay(lane, delta) => {
                if let Some(playback) = &self.playback {
                    playback.adjust_delay(lane, delta);
                }
            }
            Action::SyncSubtitle {
                lane,
                revision,
                timing,
            } => {
                if let Some(playback) = &self.playback {
                    self.transcript.cancel_step();
                    playback.sync_subtitle(lane, revision, timing);
                }
            }
            Action::Browse(lane) => {
                self.transcript.select(lane);
                self.panel = Some(Panel::Transcript);
                self.poll_transcript();
            }
            Action::StepCue(forward) => {
                let Some(playback) = &self.playback else {
                    return false;
                };
                let state = playback.snapshot();
                if !state.has_subtitles() || !state.seekable {
                    return false;
                }
                self.transcript
                    .step(&state, self.timeline_position(&state), forward);
                self.poll_transcript();
            }
            Action::Charset(lane, track, charset) => {
                if let Some(playback) = &self.playback {
                    playback.charset(lane, track, charset);
                }
            }
            Action::ReloadSubtitle(lane, revision) => {
                if let Some(playback) = &self.playback {
                    playback.reload_subtitle(lane, revision);
                }
            }
            Action::SwapSubtitles => {
                if let Some(playback) = &self.playback {
                    self.transcript.cancel_step();
                    playback.swap_subtitles();
                }
            }
            Action::Subtitle(lane, index) => {
                if let Some(playback) = &self.playback {
                    playback.subtitle(lane, index);
                }
            }
            Action::Pip => return self.toggle_pip(),
            Action::AlwaysOnTop => {
                use plico_platform::window::WindowLevel;
                self.always_on_top = !self.always_on_top;
                let level = if self.always_on_top {
                    WindowLevel::AlwaysOnTop
                } else {
                    WindowLevel::Normal
                };
                self.effects
                    .push(EffectPayload::window(WindowCommand::SetWindowLevel(level)));
            }
            Action::Resize(mode) => self.requested_size = Some(mode),
            Action::Maximize => {
                if !self.fullscreen {
                    self.effects
                        .push(EffectPayload::window(WindowCommand::ToggleMaximized));
                }
            }
            Action::Fullscreen => {
                self.close_pip();
                self.input_epoch = self.input_epoch.wrapping_add(1);
                self.fullscreen = !self.fullscreen;
                self.effects
                    .push(EffectPayload::window(WindowCommand::SetFullscreen(
                        self.fullscreen,
                    )));
            }
            Action::CustomSpeed => self.speed_input = Some(String::new()),
            Action::Speed(speed) => {
                if self.fast_forward.take().is_some() {
                    self.input_epoch = self.input_epoch.wrapping_add(1);
                    if speed == self.settings.speed
                        && let Some(playback) = &self.playback
                    {
                        playback.set_speed(speed);
                    }
                }
                self.settings.speed = speed;
            }
            Action::SaveAss(script, timing) => self.save_ass(script, timing),
            Action::SaveSubtitles(srt) => self.save_subtitles(srt),
            Action::SaveOriginal(file) => self.save_original(file),
            Action::QuickCapture(subs) => self.capture_frame(subs, capture::Destination::Quick),
            Action::ClearScreenshotFolder => self.set_screenshot_folder(None),
            Action::Capture => self.capture_frame(false, capture::Destination::Dialog),
            Action::CaptureSubtitles => self.capture_frame(true, capture::Destination::Dialog),
            Action::CopyFrame(subtitles) => {
                self.capture_frame(subtitles, capture::Destination::Clipboard)
            }
            Action::Navigate(delta) => {
                if let Some(playback) = &self.playback {
                    playback.navigate(delta);
                }
            }
            Action::Tool(tool) => {
                if matches!(tool, VideoTool::LoopRange(..)) {
                    self.transcript.cancel_step();
                    self.seek_preview = None;
                }
                if let Some(playback) = &self.playback {
                    playback.tool(tool);
                }
            }
            Action::SetPlaying(playing) => {
                self.auto_skips_left = 0;
                if let Some(playback) = &self.playback {
                    playback.set_playing(playing);
                }
            }
            Action::Stop => {
                self.auto_skips_left = 0;
                self.transcript.cancel_step();
                self.scrubbing = None;
                self.seek_preview = None;
                self.input_epoch = self.input_epoch.wrapping_add(1);
                if let Some(playback) = &self.playback {
                    playback.rewind_and_stop();
                }
            }
            Action::Toggle => {
                self.auto_skips_left = 0;
                self.input_epoch = self.input_epoch.wrapping_add(1);
                if let Some(playback) = &self.playback {
                    playback.toggle();
                }
            }
            Action::Retrace(forward) => {
                self.transcript.cancel_step();
                self.scrubbing = None;
                self.seek_preview = None;
                if let Some(playback) = &self.playback {
                    playback.retrace(forward);
                }
            }
            Action::Seek { position, now } => {
                self.transcript.cancel_step();
                if let Some(playback) = &self.playback {
                    self.seek_preview = Some((position, now + SEEK_PREVIEW));
                    playback.seek(position);
                }
            }
            Action::Mute => self.settings.volume.toggle(),
            Action::Volume(level) => self.settings.volume.set(level),
        }
        if let Some(playback) = &self.playback {
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            if previous.keep_awake != self.settings.keep_awake {
                playback.set_keep_awake(self.settings.keep_awake);
            }
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            if previous.hardware_decode != self.settings.hardware_decode {
                playback.set_hardware_decode(self.settings.hardware_decode);
            }
            if previous.watch_subtitles != self.settings.watch_subtitles {
                playback.watch_subtitles(self.settings.watch_subtitles);
            }
            if previous.caption_style != self.settings.caption_style {
                self.refresh = true;
                playback.set_caption_style(self.settings.caption_style);
            }
            if previous.mix != self.settings.mix {
                playback.set_mix(self.settings.mix);
            }
            if previous.equalizer != self.settings.equalizer {
                playback.set_equalizer(self.settings.equalizer);
            }
            if previous.speed != self.settings.speed {
                playback.set_speed(self.settings.speed);
            }
            if previous.volume != self.settings.volume {
                playback.set_gain(self.settings.volume.gain());
            }
        }
        if self.panel != Some(Panel::Playlist) {
            self.list.selection = None;
        }
        // A paused decoder may not wake the host again after a UI-only change.
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if queue_change
            || previous.volume != self.settings.volume
            || previous.speed != self.settings.speed
        {
            self.sync_media_session();
        }
        if previous.restore_playlist && !self.settings.restore_playlist {
            self.clear_playlist_session();
        }
        if previous != self.settings
            && let Some(writer) = &self.preferences
        {
            writer.save(self.settings);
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
        let Some(response) = self.seek_bar(ui, state, &mut position, duration, can_seek) else {
            self.scrubbing = None;
            return;
        };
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

    fn floating_controls(&self, state: &Snapshot) -> bool {
        (self.fullscreen || self.settings.auto_hide_controls)
            && self.panel.is_none()
            && state.frame.is_some()
            && state.state != State::Failed
            && !self.pip.active()
    }

    #[component]
    fn stage(&mut self, ui: &mut Ui<'_>, state: &Snapshot) {
        let stage = column()
            .width_full()
            .grow(1.)
            .background(Color::Literal(0x08090c))
            .radius(if self.floating_controls(state) {
                0.
            } else {
                12.
            })
            .clip(true)
            .align(Align::Center)
            .justify(Justify::Center);
        let (id, _) = stage.show_id(ui, |ui| {
            let error = match state.state {
                State::Failed => Some(state.error.as_deref().unwrap_or("Playback failed.")),
                _ if self.playback.is_none() => self.load_error.as_deref(),
                _ => None,
            };
            let network = self.path.as_deref().is_some_and(crate::media::is_url);
            let interactive = error.is_none() && (state.music() || state.frame.is_some());
            if let Some(error) = error {
                column()
                    .width_full()
                    .padding(24.)
                    .gap(6.)
                    .align(Align::Center)
                    .show(ui, |ui| {
                        text(if network {
                            "Stream unavailable"
                        } else {
                            "Could not play this file"
                        })
                        .font_size(20.)
                        .show(ui);
                        text(error)
                            .font_size(13.)
                            .color(Color::Muted)
                            .wrap(true)
                            .show(ui);
                        if network {
                            Self::stream_actions(ui, &mut self.pending, self.playback.is_some());
                            if self.list.current_web().is_some()
                                && button("Refresh web stream…").show(ui).clicked()
                            {
                                self.pending = Some(Action::RefreshPage);
                            }
                        } else if self.playback.is_some() {
                            if button("Retry").primary().show(ui).clicked() {
                                self.pending = Some(Action::RetryPlayback);
                            }
                            if self
                                .path
                                .as_deref()
                                .is_some_and(|path| self.list.current_matches(path))
                                && button("Locate file…")
                                    .disabled(self.queue_task.is_some() || self.chooser.is_some())
                                    .show(ui)
                                    .clicked()
                            {
                                self.pending = Some(Action::Choose(Picker::Locate));
                            }
                        }
                        if state.state == State::Failed
                            && self.list.can_step(true)
                            && button("Skip to next").show(ui).clicked()
                        {
                            self.pending = Some(Action::Skip(true));
                        }
                    });
            } else if state.music() {
                music::stage(
                    ui,
                    state,
                    self.path.as_deref().map(crate::media::display),
                    self.settings.caption_style.primary,
                );
            } else if let Some(frame) = &state.frame {
                if self.pip.active() {
                    if button("Return video to player").show(ui).clicked() {
                        self.pending = Some(Action::Pip);
                    }
                } else {
                    picture(
                        ui,
                        state,
                        frame,
                        self.settings.caption_style,
                        self.floating_controls(state),
                        &self.danmaku.display,
                    );
                }
            } else if self.queue_task.is_some() {
                text("Reading playlist…").color(Color::Muted).show(ui);
            } else if self.playback.is_some() {
                if network {
                    column().gap(12.).align(Align::Center).show(ui, |ui| {
                        spinner(ui, 24.);
                        text("Connecting to stream…").color(Color::Muted).show(ui);
                        Self::stream_actions(ui, &mut self.pending, state.buffering);
                    });
                } else {
                    text("Loading media…").color(Color::Muted).show(ui);
                }
            } else {
                self.welcome(ui);
            }
            if interactive && state.buffering {
                self.buffering(ui);
            } else if !self.pip.active() && interactive {
                self.media_input(ui, state);
            }
        });
        if let Some(mode) = self.requested_size.take()
            && let Some(frame) = &state.frame
            && let Some(rect) = ui.rect_of(id)
            && let Some(area) = sizing::PictureArea::measure(
                frame.dimensions(),
                ui.viewport_size(),
                [rect.width(), rect.height()],
            )
        {
            self.request_size(area, mode);
        }
    }
}

#[component]
fn picture(
    ui: &mut Ui<'_>,
    state: &Snapshot,
    frame: &Picture,
    styles: tracks::Styles,
    immersive: bool,
    dm: &danmaku::Display,
) {
    match frame {
        Picture::Bitmap(frame) => bitmap(frame)
            .size_full()
            .fit(plico::ImageFit::Contain)
            .aria_label("Video")
            .show(ui),
        #[cfg(target_os = "linux")]
        Picture::External(frame) => plico_tree::widgets::external_surface(frame.clone(), "Video")
            .size_full()
            .show(ui),
    };
    dm.show(ui, state, frame);
    for (lane, track) in [
        (Lane::Primary, &state.primary),
        (Lane::Secondary, &state.secondary),
    ] {
        let style = styles.for_lane(lane);
        if let Some(layer) = &track.styled {
            ui.widget(styled::Overlay {
                layer: layer.clone(),
                style,
                lane,
                reserve_controls: immersive && track.plain_video,
            });
        } else if let Some(caption) = &track.caption {
            tracks::caption(ui, caption, immersive, style, lane);
        }
    }
}

impl TreeView for PlayerView {
    fn theme(&self) -> Theme {
        let mut theme = Theme::dark();
        // The stock slider uses Border for its unplayed range. Lift it
        // above dark footage without brightening panel dividers elsewhere.
        if self
            .playback
            .as_ref()
            .is_some_and(|p| p.inspect_snapshot(|s| self.floating_controls(s)))
        {
            theme.border = 0x888993;
        }
        theme
    }

    #[component]
    fn show(&mut self, ui: &mut Ui<'_>) {
        // If the video region disappears (PiP, music, loading), release the hold.
        self.pending_fast_forward = None;
        let state = self.visible_snapshot().unwrap_or_default();
        self.playback_feedback(ui.now(), &state);
        if let Some(message) = self.capture.message.take() {
            self.notify(ui.now(), message);
        }
        let title = self
            .list
            .web
            .get(&self.list.current)
            .filter(|_| self.path.as_ref() == self.list.files.get(self.list.current))
            .and_then(|entry| entry.title.clone())
            .unwrap_or_else(|| {
                self.path
                    .as_ref()
                    .and_then(|path| crate::media::display(path).file_name())
                    .map_or_else(
                        || "Plico Player".into(),
                        |name| name.to_string_lossy().into_owned(),
                    )
            });
        // Report edges only. A deliberate Play while hidden must survive
        // subsequent declarations, even during continuous playback.
        let hidden = self.settings.pause_when_hidden && ui.window_occluded() && !self.pip.active();
        self.pending_hidden = (hidden != self.hidden).then_some(hidden);
        let floating = self.floating_controls(&state);
        let padding = if floating { 0. } else { 16. };
        native_drop_target(&[DropFormat::UriList], &[])
            .size_full()
            .padding(padding)
            .gap(8.)
            .background(Color::Surface)
            .show(ui, |ui, response| {
                let files = dropped_files(&response.dropped);
                if !files.is_empty() {
                    self.pending = Some(Action::Open(files));
                }
                if floating {
                    self.immersive(ui, &state, &title);
                    return;
                }
                self.header(ui, &state, &title);
                let width = ui.viewport_width() - padding * 2.;
                row()
                    .width_full()
                    .grow(1.)
                    .height(0.)
                    .min_height(0.)
                    .show(ui, |ui| self.workspace(ui, &state, width));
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
                if self.playback.is_some() {
                    self.timeline(ui, &state);
                    self.controls(ui, &state);
                }
            });
        // A narrow sidebar can replace the entire video stage.
        self.requested_size = None;
        // The first picture may replace the loading layout with a new stage.
        // Measure on the following frame, including when opening paused.
        if self.opening_window != sizing::OnOpen::Keep {
            if self.fullscreen || self.pip.active() || state.music() || state.state == State::Failed
            {
                self.opening_window = sizing::OnOpen::Keep;
            } else if state.frame.is_some() {
                match std::mem::take(&mut self.opening_window) {
                    sizing::OnOpen::Fullscreen if self.pending.is_none() => {
                        self.pending = Some(Action::Fullscreen)
                    }
                    sizing::OnOpen::Fit => self.requested_size = Some(SizeMode::Fit),
                    sizing::OnOpen::Actual => self.requested_size = Some(SizeMode::Actual),
                    _ => {}
                }
                if self.requested_size.is_some() {
                    ui.request_animation_frame();
                }
            }
        }
        self.jump_dialog(ui);
        self.speed_dialog(ui);
        self.url_dialog(ui);
        self.list_review_dialog(ui);
        self.shortcuts_dialog(ui);
    }

    fn commit_declaration(&mut self) -> bool {
        if self.fast_forward != self.pending_fast_forward {
            self.fast_forward = self.pending_fast_forward;
            if let Some(player) = &self.playback {
                player.set_speed(self.fast_forward.unwrap_or(self.settings.speed));
            }
        }
        if let Some(hidden) = self.pending_hidden.take()
            && let Some(player) = &self.playback
        {
            self.hidden = hidden;
            player.set_hidden(hidden);
        }
        let changed = self.pending.take().is_some_and(|action| self.apply(action));
        self.schedule_durations() || changed
    }

    fn discard_declaration(&mut self) {
        self.pending_fast_forward = None;
        self.pending_hidden = None;
        self.pending = None;
    }

    fn on_unhandled_key(&mut self, key: &KeyEvent, now: Duration) -> bool {
        self.shortcut(key, now)
    }

    fn take_effect(&mut self) -> Option<EffectRequest> {
        self.effects.pop()
    }

    fn set_wake_callback(&mut self, wake: plico_desktop::WakeCallback) {
        if let Some(playback) = &self.playback {
            playback.set_wake_callback(wake.clone());
        }
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if let Some(launcher) = &mut self.launcher {
            launcher.connect(wake.clone());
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
            if changed {
                self.shader_cache = Default::default();
            }
            if changed
                && self.presenter.is_some()
                && let Some(path) = self.path.clone()
                && let Some(playback) = &self.playback
            {
                let state = playback.snapshot();
                self.stop();
                self.gpu_resume = Some((path, state.position, state.wants_playback));
                self.refresh = true;
            }
            if self.gpu.is_some()
                && let Some((path, position, was_playing)) = self.gpu_resume.take()
            {
                self.open(path, Some((position, was_playing)));
                self.refresh = true;
            }
        }
        #[cfg(not(target_os = "linux"))]
        let _ = context;
        if self.initial_open {
            self.initial_open = false;
            let paths = std::mem::take(&mut self.list.files);
            if paths.is_empty() {
                self.restore_playlist_session();
            } else {
                self.accept_files(paths, false);
            }
            self.refresh = true;
        }
    }

    fn poll_updates(&mut self) -> bool {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        self.poll_media_keys();
        self.poll_pip();
        self.poll_capture();
        self.poll_location();
        self.refresh |= self.poll_danmaku();
        self.poll_playlist();
        self.refresh |= self.poll_durations();
        self.poll_page();
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        self.poll_launches();
        self.poll_transcript();
        self.refresh |= self.outputs.poll();
        self.refresh |= self.thumbnails.poll();
        #[cfg(target_os = "linux")]
        if let Some(presenter) = &mut self.presenter {
            presenter.poll();
        }
        let expired = self.poll_timer();
        if expired {
            self.auto_skips_left = 0;
        }
        let expanded = self.poll_series();
        let update = self.playback.as_ref().and_then(Playback::take_update);
        let updated = update.is_some() || expanded;
        if updated && let Some(playback) = &self.playback {
            // Keep playlist overrides and history on the same playback snapshot.
            let state = playback.snapshot();
            let mut changed_tracks = false;
            if let Some(update) = update {
                changed_tracks = update.audio_changed
                    || update.angle_changed
                    || update.captions_changed.contains(&true)
                    || !update.attached.is_empty();
                if update.feedback.is_some() {
                    self.feedback = update.feedback;
                }
                self.list.remember_subtitles(update.attached);
                if update.angle_changed {
                    self.list.remember_angle(&state.tracks);
                }
                if update.geometry_changed {
                    self.list.remember_picture(state.geometry);
                }
                if update.captions_changed.contains(&true) {
                    self.list.remember_captions(&state, update.captions_changed);
                }
                if update.audio_changed {
                    self.list.remember_audio(&state);
                }
            }
            if let Some(duration) = state.duration {
                self.list.observe_duration(duration);
            }
            if (state.frame.is_some() || state.music())
                && (changed_tracks
                    || self
                        .checkpoint
                        .is_none_or(|t| t.elapsed() >= Duration::from_secs(10))
                    || matches!(state.state, State::Ended | State::Paused))
            {
                self.remember(&state);
                if changed_tracks && state.state != State::Failed {
                    self.save_recent_tracks();
                }
                self.checkpoint = Some(std::time::Instant::now());
            }
            if state.state == State::Failed {
                self.skip_unreadable(&state);
            } else if state.state == State::Ended {
                if self.sleep.mode == sleep::Mode::End {
                    self.sleep = sleep::Timer::default();
                    self.hold_end = true;
                } else if !self.hold_end {
                    self.advance_playlist(state.seekable);
                }
            } else if !expired {
                self.hold_end = false;
            }
        }
        if self.pip.active() && (updated || self.refresh) {
            self.sync_pip();
        }
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        self.sync_media_session();
        std::mem::take(&mut self.refresh) || updated
    }

    fn complete_effect(&mut self, completion: EffectCompletion) {
        if self.complete_copy(&completion)
            || self.complete_pip(&completion)
            || self.complete_capture(&completion)
        {
            return;
        }
        let Some((_, picker)) = self.chooser.filter(|(id, _)| *id == completion.id) else {
            return;
        };
        self.chooser = None;
        self.refresh = true;
        match completion.result {
            EffectResult::ClipboardText(text) if picker == Picker::Clipboard => {
                self.queue_job(playlist::jobs::Job::Clipboard(text.unwrap_or_default()));
            }
            EffectResult::DialogPaths(Some(paths)) => {
                let mut files = paths.into_iter().map(PathBuf::from);
                if picker == Picker::Locate {
                    if let Some(path) = files.next() {
                        self.locate_file(path);
                    }
                } else if picker == Picker::ScreenshotFolder {
                    if let Some(path) = files.next().filter(|p| p.is_absolute()) {
                        self.set_screenshot_folder(Some(path));
                    }
                } else if picker == Picker::SaveList {
                    if self.list.web.values().any(|entry| entry.audio.is_some()) {
                        self.load_error=Some("M3U cannot store separate video and audio links. Remove split streams before exporting.".into());
                    } else if let Some(path) = files.next() {
                        self.review_list(
                            self.list.snapshot(),
                            playlist::review::Operation::Export(path),
                        );
                    }
                } else if picker == Picker::Danmaku {
                    if let Some(path) = files.next() {
                        self.load_xml(path);
                    }
                } else if picker == Picker::Audio {
                    if let (Some(playback), Some(file)) = (&self.playback, files.next()) {
                        playback.attach_audio(file);
                    }
                } else if let Picker::Subtitle(lane) = picker {
                    if let (Some(playback), Some(file)) = (&self.playback, files.next()) {
                        playback.attach(lane, file);
                    }
                } else {
                    self.accept_files(
                        files.collect(),
                        matches!(picker, Picker::Append | Picker::AppendFolder),
                    );
                }
            }
            EffectResult::Error { message, .. } => self.load_error = Some(message),
            _ => {}
        }
    }
}

fn dropped_files(drops: &[plico::NativeDrop]) -> Vec<PathBuf> {
    drops
        .iter()
        .flat_map(|drop| &drop.data)
        .flat_map(local_paths)
        .collect()
}

fn local_paths(data: &DropData) -> impl Iterator<Item = PathBuf> {
    let uris = match data {
        DropData::Uris(uris) => uris.as_ref(),
        _ => &[],
    };
    uris.iter()
        .filter_map(|uri| url::Url::parse(uri).ok()?.to_file_path().ok())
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
mod tests;
