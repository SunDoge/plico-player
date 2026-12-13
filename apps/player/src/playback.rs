use crate::subtitles::{Attachment, Lane, Subtitle};
use std::{
    ffi::CString,
    path::Path,
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};

use plico::Bitmap;
use snafu::Snafu;

mod caption_setup;
pub(crate) mod crop;
pub(crate) use caption_setup::CaptionSetup;
mod retry;
mod soundtracks;
mod track_match;
pub(crate) use retry::Retry;
pub(crate) use soundtracks::Soundtracks;
pub(crate) use track_match::VideoChoice;
use track_match::embedded_track;
mod zoom;
pub(crate) use zoom::{Navigation, Zoom};
mod tools;
mod video;
mod worker;
pub(crate) use tools::{
    Anime4k, Aspect, ColorControls, Deinterlace, Loop, ToneMap, VideoSettings, VideoTool,
};

mod speed;
pub(crate) use speed::Speed;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum State {
    #[default]
    Loading,
    Paused,
    Playing,
    Ended,
    Failed,
}

#[derive(Clone)]
pub(crate) enum Picture {
    Bitmap(Bitmap),
    #[cfg(target_os = "linux")]
    External(plico_renderer::ExternalSurface),
}

impl Picture {
    pub(crate) fn dimensions(&self) -> [u32; 2] {
        match self {
            Self::Bitmap(frame) => frame.dimensions(),
            #[cfg(target_os = "linux")]
            Self::External(frame) => frame.dimensions(),
        }
    }
}

/// Decoder worker counts, independent of compositor refresh and UI wake coalescing.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct VideoStats {
    pub rendered: u64,
    pub skipped: u64,
    /// Distance behind the media clock when a playing frame was selected.
    pub lateness: Duration,
}

#[derive(Clone, Default)]
pub(crate) struct Snapshot {
    pub(crate) state: State,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) seek_serial: u64,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) stopped: bool,
    pub(crate) geometry: VideoSettings,
    pub(crate) region: Loop,
    pub(crate) seek_targets: [Option<Duration>; 2],
    pub(crate) speed: Speed,
    pub(crate) wants_playback: bool,
    pub(crate) resume_after_failure: bool,
    pub(crate) input_open_failed: bool,
    pub(crate) buffering: bool,
    pub(crate) position: Duration,
    pub(crate) duration: Option<Duration>,
    pub(crate) seekable: bool,
    pub(crate) frame: Option<Picture>,
    #[cfg(target_os = "macos")]
    pub(crate) videotoolbox: bool,
    pub(crate) video_stats: VideoStats,
    pub(crate) error: Option<String>,
    pub(crate) tracks: Arc<crate::ffmpeg::Tracks>,
    pub(crate) audio: Option<i32>,
    pub(crate) replay_levels: crate::ffmpeg::ReplayLevels,
    pub(crate) output: crate::audio::OutputId,
    pub(crate) disconnected: bool,
    pub(crate) primary: Subtitle,
    pub(crate) secondary: Subtitle,
    pub(crate) audio_delay_ms: i32,
}

pub(crate) fn audio_offset(current: i32, delta: Option<i32>) -> i32 {
    delta.map_or(0, |d| current.saturating_add(d).clamp(-10_000, 10_000))
}

impl Snapshot {
    pub(crate) fn subtitle(&self, lane: Lane) -> &Subtitle {
        match lane {
            Lane::Primary => &self.primary,
            Lane::Secondary => &self.secondary,
        }
    }

    pub(crate) fn has_subtitles(&self) -> bool {
        self.primary.track.is_some() || self.secondary.track.is_some()
    }

    pub(crate) fn external_subtitle_revision(&self, lane: Lane) -> Option<u64> {
        let sub = self.subtitle(lane);
        let track = self.tracks.subtitles.get(sub.track?)?;
        (track.external.is_some() && track.download.is_none()).then_some(sub.revision)
    }

    pub(crate) fn dual_subtitles(&self) -> bool {
        self.primary.track.is_some() && self.secondary.track.is_some()
    }

    pub(crate) fn can_sync_audio(&self) -> bool {
        self.seekable && self.tracks.has_video && self.audio.is_some()
    }

    pub(crate) fn music(&self) -> bool {
        !self.tracks.has_video && self.audio.is_some()
    }
}

#[derive(Debug, Snafu)]
pub(crate) enum Error {
    #[snafu(display("Could not resolve media path: {source}"))]
    Resolve { source: std::io::Error },
    #[snafu(display("Invalid media path: {source}"))]
    Path { source: std::ffi::NulError },
    #[snafu(display("Could not start the playback worker: {source}"))]
    Worker { source: std::io::Error },
}

pub(crate) struct Start {
    pub angle: Option<VideoChoice>,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub keep_awake: KeepAwake,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub hardware_decode: bool,
    pub web_title: Option<String>,
    pub web_audio: Option<std::path::PathBuf>,
    pub geometry: VideoSettings,
    pub caption_setup: CaptionSetup,
    pub soundtracks: Option<Soundtracks>,
    pub attachments: Vec<Attachment>,
    pub retry: Option<Arc<Retry>>,
    pub output: crate::audio::OutputId,
    pub render_context: crate::native::RenderContext,
    pub languages: crate::language::Languages,
    pub auto_subtitles: bool,
    pub gain: f32,
    pub mix: crate::audio::Mix,
    pub equalizer: crate::audio::Equalizer,
    pub speed: Speed,
    pub position: Duration,
    pub paused: bool,
}

enum Command {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    KeepAwake(KeepAwake),
    Navigate(Navigation),
    Tool(VideoTool),
    Play(Option<bool>),
    Hidden(bool),
    RewindAndStop,
    Seek(SeekRequest),
    Gain(f32),
    Mix(crate::audio::Mix),
    Equalizer(crate::audio::Equalizer),
    Speed(Speed),
    Video(i32),
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    HardwareDecode(bool),
    Audio(Option<i32>),
    Output(crate::audio::OutputId),
    Subtitle(Lane, Option<usize>),
    SwapSubtitles,
    ReloadSubtitle(Lane, u64),
    WatchSubtitles(Option<std::sync::Weak<mpsc::Sender<Command>>>),
    SubtitleEdited(Arc<()>),
    Charset(Lane, usize, crate::subtitles::Charset),
    Cycle(TrackCycle),
    CaptionStyle(crate::subtitles::Styles),
    Delay(Lane, Option<i32>),
    SyncSubtitle {
        lane: Lane,
        revision: u64,
        timing: crate::subtitles::Timing,
    },
    AudioDelay(Option<i32>),
    Attach(Attachment),
    OnlineSubtitle(Lane, tempfile::TempPath),
    AttachAudio(std::path::PathBuf),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TrackCycle {
    Audio,
    Subtitle(Lane),
}

#[derive(Clone, Copy)]
enum SeekRequest {
    To(Duration),
    Back,
    Forward,
}

pub(crate) enum Feedback {
    SkippedFile,
    AngleUnavailable,
    Track(TrackCycle),
    Position(Duration),
}

#[derive(Default)]
pub(crate) struct Update {
    pub feedback: Option<Feedback>,
    pub attached: Vec<Attachment>,
    pub audio_changed: bool,
    pub geometry_changed: bool,
    pub angle_changed: bool,
    pub captions_changed: [bool; 2],
}

#[derive(Default)]
struct Events {
    update: Update,
    snapshot: Snapshot,
    dirty: bool,
    wake: Option<plico_desktop::WakeCallback>,
}

pub(crate) struct Playback {
    initial_position: Duration,
    retry: Option<Arc<Retry>>,
    io: Option<Arc<crate::ffmpeg::StreamIo>>,
    worker: std::thread::JoinHandle<()>,
    tx: Arc<mpsc::Sender<Command>>,
    events: Arc<Mutex<Events>>,
}

impl Playback {
    pub(crate) fn open(
        path: &Path,
        start: Start,
        wake: Option<plico_desktop::WakeCallback>,
        #[cfg(target_os = "linux")] remote: Option<crate::gpu::RemoteVideo>,
    ) -> Result<Self, Error> {
        let network = crate::media::is_url(path);
        let initial_position = start.position;
        let retry = start.retry.clone();
        let file = if network {
            path.to_owned()
        } else {
            std::path::absolute(path).map_err(|source| Error::Resolve { source })?
        };
        let path = CString::new(file.as_os_str().as_encoded_bytes())
            .map_err(|source| Error::Path { source })?;
        let (tx, rx) = mpsc::channel();
        let events = Arc::new(Mutex::new(Events {
            snapshot: Snapshot {
                wants_playback: !start.paused,
                output: start.output.clone(),
                speed: start.speed,
                ..Snapshot::default()
            },
            wake,
            ..Events::default()
        }));
        let io = network.then(|| {
            let events = events.clone();
            Arc::new(crate::ffmpeg::StreamIo::new(move |waiting| {
                publish(&events, |s| s.buffering = waiting);
            }))
        });
        let interrupt = io.clone();
        let updates = Arc::clone(&events);
        let worker = std::thread::Builder::new()
            .name("plico-player".into())
            .spawn(move || {
                if let Err(error) = worker::run(
                    crate::ffmpeg::Source {
                        path: &path,
                        io: interrupt.as_ref(),
                    },
                    &file,
                    start,
                    rx,
                    &updates,
                    #[cfg(target_os = "linux")]
                    remote,
                ) {
                    fail(&updates, error, false);
                }
            })
            .map_err(|source| Error::Worker { source })?;
        Ok(Self {
            initial_position,
            retry,
            tx: Arc::new(tx),
            events,
            worker,
            io,
        })
    }

    pub(crate) fn stop(self) -> std::thread::JoinHandle<()> {
        if let Some(io) = self.io {
            io.cancel();
        }
        drop(self.tx);
        self.worker
    }

    pub(crate) fn snapshot(&self) -> Snapshot {
        self.inspect_snapshot(Clone::clone)
    }

    pub(crate) fn inspect_snapshot<T>(&self, read: impl FnOnce(&Snapshot) -> T) -> T {
        read(&self.events.lock().unwrap().snapshot)
    }

    pub(crate) fn set_wake_callback(&self, wake: plico_desktop::WakeCallback) {
        self.events.lock().unwrap().wake = Some(wake);
    }

    pub(crate) fn take_update(&self) -> Option<Update> {
        let mut events = self.events.lock().unwrap();
        std::mem::take(&mut events.dirty).then(|| std::mem::take(&mut events.update))
    }

    pub(crate) fn navigate(&self, delta: Navigation) {
        let _ = self.tx.send(Command::Navigate(delta));
    }

    pub(crate) fn tool(&self, tool: VideoTool) {
        let _ = self.tx.send(Command::Tool(tool));
    }

    pub(crate) fn set_playing(&self, playing: bool) {
        let _ = self.tx.send(Command::Play(Some(playing)));
    }

    pub(crate) fn rewind_and_stop(&self) {
        let _ = self.tx.send(Command::RewindAndStop);
    }

    pub(crate) fn set_hidden(&self, hidden: bool) {
        let _ = self.tx.send(Command::Hidden(hidden));
    }

    pub(crate) fn toggle(&self) {
        let _ = self.tx.send(Command::Play(None));
    }

    pub(crate) fn retrace(&self, forward: bool) {
        let _ = self.tx.send(Command::Seek(if forward {
            SeekRequest::Forward
        } else {
            SeekRequest::Back
        }));
    }

    pub(crate) fn seek(&self, position: Duration) {
        let _ = self.tx.send(Command::Seek(SeekRequest::To(position)));
    }

    pub(crate) fn output(&self, device: crate::audio::OutputId) {
        let _ = self.tx.send(Command::Output(device));
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn set_keep_awake(&self, mode: KeepAwake) {
        let _ = self.tx.send(Command::KeepAwake(mode));
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn set_hardware_decode(&self, enabled: bool) {
        let _ = self.tx.send(Command::HardwareDecode(enabled));
    }
    pub(crate) fn video(&self, index: i32) {
        let _ = self.tx.send(Command::Video(index));
    }

    pub(crate) fn audio(&self, track: Option<i32>) {
        let _ = self.tx.send(Command::Audio(track));
    }

    pub(crate) fn attach_audio(&self, path: std::path::PathBuf) {
        let _ = self.tx.send(Command::AttachAudio(path));
    }

    pub(crate) fn online_subtitle(&self, lane: Lane, path: tempfile::TempPath) {
        let _ = self.tx.send(Command::OnlineSubtitle(lane, path));
    }

    pub(crate) fn attach(&self, lane: Lane, path: std::path::PathBuf) {
        let _ = self
            .tx
            .send(Command::Attach(Attachment { lane, file: path }));
    }

    pub(crate) fn adjust_audio_delay(&self, delta_ms: Option<i32>) {
        let _ = self.tx.send(Command::AudioDelay(delta_ms));
    }

    pub(crate) fn adjust_delay(&self, lane: Lane, delta_ms: Option<i32>) {
        let _ = self.tx.send(Command::Delay(lane, delta_ms));
    }

    pub(crate) fn sync_subtitle(
        &self,
        lane: Lane,
        revision: u64,
        timing: crate::subtitles::Timing,
    ) {
        let _ = self.tx.send(Command::SyncSubtitle {
            lane,
            revision,
            timing,
        });
    }

    pub(crate) fn watch_subtitles(&self, enabled: bool) {
        // A live watcher must not keep a stopped worker's channel open.
        let sender = enabled.then(|| Arc::downgrade(&self.tx));
        let _ = self.tx.send(Command::WatchSubtitles(sender));
    }

    pub(crate) fn reload_subtitle(&self, lane: Lane, revision: u64) {
        let _ = self.tx.send(Command::ReloadSubtitle(lane, revision));
    }

    pub(crate) fn swap_subtitles(&self) {
        let _ = self.tx.send(Command::SwapSubtitles);
    }

    pub(crate) fn cycle_track(&self, track: TrackCycle) {
        let _ = self.tx.send(Command::Cycle(track));
    }

    pub(crate) fn charset(&self, lane: Lane, track: usize, charset: crate::subtitles::Charset) {
        let _ = self.tx.send(Command::Charset(lane, track, charset));
    }

    pub(crate) fn subtitle(&self, lane: Lane, track: Option<usize>) {
        let _ = self.tx.send(Command::Subtitle(lane, track));
    }

    pub(crate) fn set_speed(&self, speed: Speed) {
        let _ = self.tx.send(Command::Speed(speed));
    }

    pub(crate) fn set_caption_style(&self, style: crate::subtitles::Styles) {
        let _ = self.tx.send(Command::CaptionStyle(style));
    }

    pub(crate) fn set_equalizer(&self, settings: crate::audio::Equalizer) {
        let _ = self.tx.send(Command::Equalizer(settings));
    }

    pub(crate) fn set_mix(&self, mix: crate::audio::Mix) {
        let _ = self.tx.send(Command::Mix(mix));
    }

    pub(crate) fn set_gain(&self, gain: f32) {
        let _ = self.tx.send(Command::Gain(gain));
    }
}

fn fail(updates: &Mutex<Events>, error: String, input_open_failed: bool) {
    publish(updates, |snapshot| {
        snapshot.state = State::Failed;
        snapshot.resume_after_failure = snapshot.wants_playback;
        snapshot.wants_playback = false;
        snapshot.input_open_failed = input_open_failed;
        snapshot.error = Some(error);
    });
}

fn publish(events: &Mutex<Events>, apply: impl FnOnce(&mut Snapshot)) {
    publish_event(events, |events| apply(&mut events.snapshot));
}

fn publish_event(events: &Mutex<Events>, apply: impl FnOnce(&mut Events)) {
    let wake = {
        let mut events = events.lock().unwrap();
        apply(&mut events);
        if std::mem::replace(&mut events.dirty, true) {
            None
        } else {
            events.wake.clone()
        }
    };
    if let Some(wake) = wake {
        wake();
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum KeepAwake {
    #[default]
    Playing,
    Video,
    Never,
}
