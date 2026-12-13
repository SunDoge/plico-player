use crate::subtitles::Lane;
use std::{
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};

use crate::{
    audio::Audio,
    ffmpeg::{self, Captions, Tracks},
    native::VideoFrame,
};

mod angle;
mod history;
mod pacing;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod power;
mod sound;
mod subtitles;
mod tools;
use super::{Loop, VideoSettings, VideoTool, video::Decoder};

use super::{Command, Events, Picture, Speed, State, publish};

const TICK: Duration = Duration::from_millis(8);
const FRAME_LATENESS: Duration = Duration::from_millis(90);

struct Session<'a> {
    video: Option<Decoder>,
    render_context: crate::native::RenderContext,
    #[cfg(target_os = "linux")]
    remote: Option<crate::gpu::RemoteVideo>,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    hardware_decode: bool,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    keep_awake: super::KeepAwake,
    source: ffmpeg::Source<'a>,
    shared: Option<ffmpeg::SharedInput>,
    web_audio: Option<std::ffi::CString>,
    stepped: bool,
    tracks: Arc<Tracks>,
    languages: crate::language::Languages,
    captions: [subtitles::Reader; 2],
    subtitle_events: Option<std::sync::Weak<mpsc::Sender<Command>>>,
    caption_style: crate::subtitles::Styles,
    audio_delay_ms: i32,
    speed: Speed,
    mix: crate::audio::Mix,
    equalizer: crate::audio::Equalizer,
    gain: f32,
    audio: Option<Audio>,
    output: crate::audio::OutputId,
    pending: Option<VideoFrame>,
    video_stats: super::VideoStats,
    updates: &'a Mutex<Events>,
    duration: Option<Duration>,
    seekable: bool,
    playing: bool,
    resume_on_show: bool,
    position: Duration,
    wall: Instant,
    preview: bool,
    displayed: Option<VideoFrame>,
    raw_is_displayed: bool,
    geometry: VideoSettings,
    region: Loop,
    history: history::History,
    eof: bool,
    ended: bool,
}

pub(super) fn run(
    source: ffmpeg::Source<'_>,
    file: &std::path::Path,
    start: super::Start,
    rx: mpsc::Receiver<Command>,
    updates: &Mutex<Events>,
    #[cfg(target_os = "linux")] remote: Option<crate::gpu::RemoteVideo>,
) -> Result<(), String> {
    let mut startup = crate::startup::Startup::new();
    let gain = start.gain;
    let input = match ffmpeg::Input::from_source(source) {
        Ok(input) => input,
        Err(error) => {
            super::fail(updates, error, true);
            return Ok(());
        }
    };
    startup.mark("probe");
    let mut tracks = input.tracks();
    if let Some(title) = start.web_title {
        tracks.title = Some(title);
    }
    let (duration, seekable) = input.info();
    let retry = start.retry.as_deref();
    let geometry = retry.map_or(start.geometry, |r| r.geometry);
    let position = if seekable && duration.is_none_or(|d| start.position < d) {
        start.position
    } else {
        Duration::ZERO
    };
    let mut prepared = None;
    let (video, input, shared) = if source.io.is_some() && tracks.has_video {
        // Never perform network I/O on the window thread's Vulkan queue.
        // Network variants can be adaptive renditions. Only expose the
        // stream subscribed to by the shared packet queue as a video track.
        tracks
            .videos
            .retain(|v| Some(v.index) == tracks.video_index);
        let shared = ffmpeg::SharedInput::new(input, &tracks);
        let video = Decoder::Buffered(crate::native::Video::from_decoder(
            shared.video()?,
            start.render_context.clone(),
        ));
        (Some(video), None, Some(shared))
    } else {
        // Local audio owns the probe when present. Otherwise its demuxer
        // and buffered packets can go directly to the software video decoder.
        let mut input = Some(input);
        let mut probed = if tracks.audio.is_empty() {
            input.take()
        } else {
            None
        };
        let video = if tracks.has_video {
            let choice = if seekable && source.io.is_none() {
                retry
                    .and_then(|r| r.angle.as_ref())
                    .or(start.angle.as_ref())
            } else {
                None
            };
            let (decoder, picture) = angle::open_initial(
                &mut tracks,
                choice,
                position,
                geometry,
                updates,
                &mut |index| {
                    Decoder::open(
                        source.path,
                        probed.take(),
                        index,
                        start.render_context.clone(),
                        #[cfg(target_os = "linux")]
                        remote.clone().filter(|_| start.hardware_decode),
                        #[cfg(target_os = "macos")]
                        start.hardware_decode,
                    )
                },
            )?;
            prepared = picture;
            Some(decoder)
        } else {
            None
        };
        // A retry after playback started already carries the original sidecars
        // and their encoding choices. Discovering again would duplicate them.
        if source.io.is_none() && start.retry.is_none() {
            tracks.discover(file);
        }
        (video, input, None)
    };
    startup.mark("video_open");
    // DASH video and audio use separate HTTP readers. Both share the session
    // interrupt and buffering callbacks, but each owns its demuxer and seeks.
    let web_audio = start
        .web_audio
        .as_deref()
        .map(|path| {
            if source.io.is_none() || !tracks.has_video || !crate::media::is_url(path) {
                return Err("Invalid audio stream source");
            }
            std::ffi::CString::new(path.as_os_str().as_encoded_bytes())
                .map_err(|_| "Invalid audio URL")
        })
        .transpose()?;
    let audio_source = ffmpeg::Source {
        path: web_audio.as_deref().unwrap_or(source.path),
        io: source.io,
    };
    let (input, audio_shared) = if web_audio.is_some() {
        let audio = ffmpeg::Input::from_source(audio_source)?;
        let info = audio.tracks();
        if info.audio.is_empty() {
            return Err("The separate stream has no audio track".into());
        }
        tracks.audio = info.audio;
        tracks.default_audio = info.default_audio;
        (Some(audio), None)
    } else {
        (input, shared.as_ref())
    };
    let preferred = tracks.preferred_audio(start.languages.audio);
    let soundtracks = start
        .soundtracks
        .filter(|saved| source.io.is_none() && saved.valid());
    let manual = if let Some(saved) = retry {
        saved.restore_files(&mut tracks);
        saved.audio(&tracks)
    } else {
        soundtracks
            .as_ref()
            .and_then(|saved| saved.initial_audio(&tracks))
    };
    let selected = manual.unwrap_or(preferred);
    let (selected_audio, audio) = open_audio(
        input,
        audio_shared,
        audio_source,
        selected,
        tracks.default_audio,
    );
    startup.mark("audio_decode_open");
    // Register every queued path, but only open the last playable track per lane.
    // Resolve explicit secondary choices before any automatic primary selection.
    let mut queued = [Vec::new(), Vec::new()];
    if retry.is_none() {
        for attachment in start.attachments {
            if attachment.file.is_file()
                && let Ok(index) = tracks.attach(&attachment.file)
            {
                queued[attachment.lane as usize].push(index);
            }
        }
    }
    let tracks = Arc::new(tracks);
    let audio = audio.and_then(|decoder| {
        decoder
            .map(|d| Audio::start(d, start.output.clone()))
            .transpose()
    });
    let (mut audio, audio_error) = match audio {
        Ok(None) if video.is_none() => return Err("No playable audio or video track".into()),
        Ok(Some((audio, error))) => (Some(audio), error),
        Ok(None) => (None, None),
        Err(error) if video.is_none() => return Err(error),
        Err(error) => (None, Some(error)),
    };
    startup.mark("audio_output");
    if let Some(output) = &mut audio {
        output.set_equalizer(start.equalizer);
        output.set_gain(gain);
        output.set_mix(start.mix);
    }
    let disconnected = audio.as_ref().is_some_and(Audio::disconnected);
    let mut session = Session {
        web_audio,
        shared,
        output: start.output,
        stepped: false,
        source,
        speed: Speed::NORMAL,
        gain,
        mix: start.mix,
        equalizer: start.equalizer,
        captions: Default::default(),
        subtitle_events: None,
        caption_style: Default::default(),
        audio_delay_ms: 0,
        tracks: tracks.clone(),
        languages: start.languages,
        video,
        render_context: start.render_context,
        #[cfg(target_os = "linux")]
        remote,
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        hardware_decode: start.hardware_decode,
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        keep_awake: start.keep_awake,
        audio,
        pending: None,
        video_stats: Default::default(),
        updates,
        duration,
        seekable,
        resume_on_show: false,
        playing: !start.paused && !disconnected,
        position: Duration::ZERO,
        wall: Instant::now(),
        preview: tracks.has_video,
        displayed: None,
        raw_is_displayed: false,
        geometry,
        history: Default::default(),
        region: retry
            .map(|r| r.region(seekable, duration))
            .unwrap_or_default(),
        eof: false,
        ended: false,
    };
    publish(updates, |snapshot| {
        snapshot.tracks = tracks.clone();
        snapshot.geometry = session.geometry;
        snapshot.region = session.region;
        snapshot.disconnected = disconnected;
        snapshot.audio_selection(session.audio.as_ref(), selected_audio);
        snapshot.duration = duration;
        snapshot.seekable = seekable;
        snapshot.error = audio_error;
    });
    let restore = match retry {
        Some(saved) => saved.soundtracks.as_ref(),
        None => {
            session.initial_subtitles(queued, start.auto_subtitles, start.caption_setup);
            soundtracks.as_ref()
        }
    };
    if let Some(saved) = restore
        && session.seekable
        && session.video.is_some()
    {
        session.restore_audio(saved, manual == Some(selected_audio))?;
    }
    if let Some(saved) = retry {
        session.restore_subtitles(saved);
    }
    startup.mark("restore_tracks");
    if let Some(picture) = prepared {
        if !position.is_zero() {
            session.finish_seek(position)?;
        }
        session.present_angle(picture);
        session.wall = Instant::now();
        session.update_transport();
    } else if !position.is_zero() {
        if let Err(error) = session.seek(position) {
            session.report(error);
        }
        session.update_transport();
    }
    if start.speed != Speed::NORMAL {
        session.apply(Command::Speed(start.speed))?;
    }
    startup.mark("initial_seek");
    session.run(rx, startup)
}

fn open_audio(
    mut input: Option<ffmpeg::Input>,
    shared: Option<&ffmpeg::SharedInput>,
    source: ffmpeg::Source<'_>,
    preferred: Option<i32>,
    default: Option<i32>,
) -> (Option<i32>, Result<Option<ffmpeg::Decoder>, String>) {
    let Some(mut index) = preferred else {
        return (None, Ok(None));
    };
    let mut decode = |index| match shared {
        Some(shared) => shared.audio(index),
        None => match input.take() {
            Some(input) => input.audio_track(index),
            None => ffmpeg::Input::from_source(source)?.audio_track(index),
        },
    };
    // A tagged but unsupported stream must not silence a playable file.
    let mut decoder = decode(index);
    if decoder.is_err()
        && let Some(fallback) = default.filter(|i| *i != index)
    {
        index = fallback;
        decoder = decode(index);
    }
    (Some(index), decoder.map(Some))
}

impl super::Snapshot {
    fn audio_selection(&mut self, audio: Option<&Audio>, index: Option<i32>) {
        self.audio = audio.and(index);
        self.replay_levels = audio.map(Audio::replay_levels).unwrap_or_default();
    }
}

impl Session<'_> {
    fn run(
        mut self,
        rx: mpsc::Receiver<Command>,
        startup: crate::startup::Startup,
    ) -> Result<(), String> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let mut power = power::PlaybackPower::default();
        let mut startup = Some(startup);
        loop {
            match rx.try_recv() {
                Ok(command) => self.receive(command, &rx)?,
                Err(mpsc::TryRecvError::Disconnected) => return Ok(()),
                Err(mpsc::TryRecvError::Empty) => {}
            }
            let reload = self.refresh_edited_subtitles();
            self.tick()?;
            if let Some(mut timing) = startup.take() {
                timing.mark("first_tick");
            }
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            power.update(self.keep_awake, self.playing, self.video.is_some());

            // Poll commands and refill audio between subtitle batches without
            // inserting a frame delay for every 128 packets of a local subtitle scan.
            if !self.preview
                && self
                    .captions
                    .iter()
                    .any(|c| c.gathering_subtitles(self.position))
            {
                continue;
            }
            let idle = !self.playing
                && !self.preview
                && !self.captions.iter().any(|c| c.needs_data(self.position));
            if idle && reload.is_none() {
                match rx.recv() {
                    Ok(command) => self.receive(command, &rx)?,
                    Err(_) => return Ok(()),
                }
            } else {
                let mut wait = if idle {
                    Duration::MAX
                } else {
                    self.next_wait()
                };
                if let Some(at) = reload {
                    wait = wait.min(at.saturating_duration_since(Instant::now()));
                }
                if wait.is_zero() {
                    // The loop polls commands before doing any further work.
                    continue;
                }
                match rx.recv_timeout(wait) {
                    Ok(command) => self.receive(command, &rx)?,
                    Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                }
            }
        }
    }

    // Compose pointer deltas in order before touching the decoder. A paused
    // frame only needs one re-render for the whole burst, even on software.
    fn receive(&mut self, command: Command, rx: &mpsc::Receiver<Command>) -> Result<(), String> {
        let Command::Navigate(first) = command else {
            return self.apply(command);
        };
        let mut geometry = self.geometry;
        geometry.zoom = geometry.zoom.navigate(first);
        let mut next = None;
        for _ in 0..128 {
            match rx.try_recv() {
                Ok(Command::Navigate(delta)) => geometry.zoom = geometry.zoom.navigate(delta),
                other => {
                    next = other.ok();
                    break;
                }
            }
        }
        if geometry != self.geometry {
            self.apply(Command::Tool(VideoTool::VideoSettings(geometry)))?;
        }
        if let Some(command) = next {
            self.apply(command)?;
        }
        Ok(())
    }

    fn play(&mut self, wanted: Option<bool>) -> Result<(), String> {
        if !self.playing
            && self.audio.as_ref().is_some_and(Audio::disconnected)
            && wanted != Some(false)
            && let Err(error) = self.switch_output(self.output.clone())
        {
            self.report(error);
            return Ok(());
        }
        if wanted == Some(self.playing) {
            return Ok(());
        }
        if self.ended {
            if !self.seekable {
                return Ok(());
            }
            self.seek(Duration::ZERO)?;
        } else if self.stepped {
            self.seek(self.position)?;
        }
        self.playing = !self.playing;
        self.wall = Instant::now();
        self.update_transport();
        if let Some(audio) = &mut self.audio {
            audio.play(self.playing && !self.preview);
        }
        Ok(())
    }

    fn select_audio(&mut self, index: Option<i32>) {
        match self.switch_audio(index) {
            Ok(()) => super::publish_event(self.updates, |events| {
                events.update.audio_changed = true;
                let s = &mut events.snapshot;
                s.audio_selection(self.audio.as_ref(), index);
                s.disconnected = self.audio.as_ref().is_some_and(Audio::disconnected);
                s.error = None;
            }),
            Err(e) => self.report(e),
        }
    }

    fn apply(&mut self, command: Command) -> Result<(), String> {
        let previous = matches!(
            &command,
            Command::Delay(..)
                | Command::SyncSubtitle { .. }
                | Command::SwapSubtitles
                | Command::Subtitle(..)
                | Command::Charset(..)
                | Command::Cycle(super::TrackCycle::Subtitle(_))
                | Command::Attach(_)
        )
        .then(|| self.caption_versions());
        match command {
            Command::Navigate(_) => unreachable!("navigation is composed by receive"),
            Command::Tool(tool) => {
                if matches!(tool, VideoTool::Frame(_)) {
                    self.resume_on_show = false;
                }
                if let Err(error) = self.tool(tool) {
                    self.report(error);
                }
            }
            Command::RewindAndStop => {
                self.resume_on_show = false;
                self.playing = false;
                if let Some(audio) = &mut self.audio {
                    audio.play(false);
                }
                if self.seekable
                    && let Err(error) = self.seek(Duration::ZERO)
                {
                    self.report(error);
                }
                self.update_transport();
                #[cfg(any(target_os = "linux", target_os = "macos"))]
                publish(self.updates, |s| s.stopped = true);
            }
            Command::Hidden(hidden) => {
                // Decide on the worker, in order with media keys and seek
                // commands. UI snapshots can be a frame behind the transport.
                if hidden {
                    if self.playing
                        && self.video.is_some()
                        && self.seekable
                        && self.duration.is_some()
                    {
                        self.play(Some(false))?;
                        self.resume_on_show = true;
                    }
                } else if std::mem::take(&mut self.resume_on_show)
                    && !self.ended
                    && !self.audio.as_ref().is_some_and(Audio::disconnected)
                {
                    self.play(Some(true))?;
                }
            }
            Command::Play(wanted) => {
                self.resume_on_show = false;
                self.play(wanted)?;
            }
            Command::Seek(request) => self.user_seek(request),
            Command::Output(id) => {
                if let Err(error) = self.switch_output(id) {
                    self.report(error);
                }
            }
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            Command::KeepAwake(mode) => self.keep_awake = mode,
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            Command::HardwareDecode(enabled) => {
                self.hardware_decode = enabled;
                #[cfg(target_os = "linux")]
                let switch = self.remote.is_some()
                    && matches!(self.video, Some(Decoder::Vulkan(_))) != enabled;
                #[cfg(target_os = "macos")]
                let switch = true;
                if switch
                    && self.seekable
                    && self.source.io.is_none()
                    && let Some(index) = self.tracks.video_index
                    && let Err(error) = self.change_decoder(index)
                {
                    self.report(error);
                }
            }
            Command::Video(index) => {
                if let Err(error) = self.switch_video(index) {
                    self.report(error);
                }
            }
            Command::Audio(index) => self.select_audio(index),
            Command::CaptionStyle(style) => self.caption_style = style,
            Command::AttachAudio(path) => match self.attach_audio(&path) {
                Ok(index) => super::publish_event(self.updates, |events| {
                    events.update.audio_changed = true;
                    let s = &mut events.snapshot;
                    s.tracks = self.tracks.clone();
                    s.audio_selection(self.audio.as_ref(), Some(index));
                    s.error = None;
                }),
                Err(e) => self.report(e),
            },
            Command::OnlineSubtitle(lane, path) => {
                if let Err(e) = self.attach_subtitle(lane, |tracks| tracks.attach_download(path)) {
                    self.report(e);
                }
            }
            Command::Attach(track) => {
                match self.attach_subtitle(track.lane, |tracks| tracks.attach(&track.file)) {
                    Ok(()) => super::publish_event(self.updates, |events| {
                        events.update.attached.push(track)
                    }),
                    Err(e) => self.report(e),
                }
            }
            Command::Charset(lane, track, charset) => self.change_charset(lane, track, charset),
            Command::WatchSubtitles(sender) => self.watch_subtitles(sender),
            Command::SubtitleEdited(token) => self.subtitle_edited(token),
            Command::ReloadSubtitle(lane, revision) => self.reload_subtitle(lane, revision),
            Command::SwapSubtitles => self.swap_subtitles(),
            Command::Subtitle(lane, index) => self.select_subtitle(lane, index),
            Command::Cycle(track) => {
                // Resolve against the last completed switch, even when several
                // key presses arrived before the next UI frame.
                match track {
                    super::TrackCycle::Audio => {
                        let current = self.updates.lock().unwrap().snapshot.audio;
                        let list = &self.tracks.audio;
                        if list.is_empty() {
                            return Ok(());
                        }
                        let next = list
                            .iter()
                            .position(|t| Some(t.index) == current)
                            .map_or(0, |i| (i + 1) % list.len());
                        self.select_audio(Some(list[next].index));
                    }
                    super::TrackCycle::Subtitle(lane) => self.cycle_subtitle(lane),
                }
                super::publish_event(self.updates, |events| {
                    events.update.feedback = events
                        .snapshot
                        .error
                        .is_none()
                        .then_some(super::Feedback::Track(track));
                });
            }
            Command::AudioDelay(delta) => {
                if self.seekable && self.video.is_some() && self.audio.is_some() {
                    let delay = super::audio_offset(self.audio_delay_ms, delta);
                    if delay != self.audio_delay_ms {
                        match self.retime_audio(self.speed, delay, None) {
                            Ok(()) => {
                                self.audio_delay_ms = delay;
                                super::publish_event(self.updates, |events| {
                                    events.snapshot.audio_delay_ms = delay;
                                    events.update.audio_changed = true;
                                });
                            }
                            Err(e) => self.report(e),
                        }
                    }
                }
            }
            Command::Delay(lane, delta) => self.adjust_delay(lane, delta),
            Command::SyncSubtitle {
                lane,
                revision,
                timing,
            } => self.sync_subtitle(lane, revision, timing),
            Command::Speed(speed) => {
                if self.speed != speed {
                    if let Err(error) = self.retime_audio(speed, self.audio_delay_ms, None) {
                        publish(self.updates, |s| {
                            s.speed = self.speed;
                            s.error = Some(error);
                        });
                        return Ok(());
                    }
                    self.speed = speed;
                    publish(self.updates, |s| s.speed = speed);
                }
            }
            Command::Equalizer(settings) => {
                self.equalizer = settings;
                if let Some(audio) = &mut self.audio {
                    audio.set_equalizer(settings);
                }
            }
            Command::Mix(mix) => {
                self.mix = mix;
                if let Some(audio) = &self.audio {
                    audio.set_mix(mix);
                }
            }
            Command::Gain(gain) => {
                self.gain = gain;
                if let Some(audio) = &self.audio {
                    audio.set_gain(gain);
                }
            }
        }
        if let Some(before) = previous {
            let after = self.caption_versions();
            if before != after {
                super::publish_event(self.updates, |events| {
                    for i in 0..2 {
                        events.update.captions_changed[i] |= before[i] != after[i];
                    }
                });
            }
        }
        Ok(())
    }

    fn seek_video(&mut self, target: Duration, delay: i32) -> Result<(), String> {
        let mut decode_at = if self.duration == Some(target) {
            target.saturating_sub(Duration::from_micros(1))
        } else {
            target
        };
        if self.shared.is_some() && delay > 0 {
            // A delayed soundtrack needs earlier packets than the picture.
            decode_at = decode_at.saturating_sub(Duration::from_millis(delay as u64));
        }
        if let Some(video) = &mut self.video {
            video.seek(decode_at)?;
            self.raw_is_displayed = false;
            self.pending = None;
            self.preview = true;
            self.eof = false;
            self.stepped = false;
        }
        Ok(())
    }

    fn seek(&mut self, target: Duration) -> Result<(), String> {
        let target = self.duration.map_or(target, |limit| target.min(limit));
        if self.video.is_none() && self.duration == Some(target) {
            self.finish();
            return Ok(());
        }
        let delay = if self.audio.as_ref().is_some_and(Audio::follows_video) {
            self.audio_delay_ms
        } else {
            0
        };
        self.seek_video(target, delay)?;
        self.finish_seek(target)
    }

    fn finish_seek(&mut self, target: Duration) -> Result<(), String> {
        self.align_streams(target)?;
        self.position = target;
        self.wall = Instant::now();
        self.ended = false;
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        publish(self.updates, |s| {
            s.position = target;
            s.stopped = false;
            s.seek_serial = s.seek_serial.wrapping_add(1);
        });
        Ok(())
    }

    fn report(&self, error: String) {
        publish(self.updates, |snapshot| snapshot.error = Some(error));
    }

    fn tick(&mut self) -> Result<(), String> {
        let now = Instant::now();
        // CPAL's clock stops on underrun. The wall clock used by silent
        // video must likewise exclude time spent waiting on the transport.
        let stalled = self.source.io.map_or(Duration::ZERO, |io| io.take_stall());
        if self.playing && !self.preview {
            let elapsed = now
                .saturating_duration_since(self.wall)
                .saturating_sub(stalled)
                .mul_f64(self.speed.factor());
            match self.audio.as_mut().map(Audio::tick) {
                Some(Ok(Some(position))) => self.position = self.position.max(position),
                Some(Ok(None)) if self.video.is_none() => {
                    if let Loop::Range(a, _) = self.region {
                        self.seek(a)?;
                    } else {
                        self.finish();
                    }
                }
                Some(Err(error)) if self.audio.as_ref().is_some_and(Audio::disconnected) => {
                    self.playing = false;
                    if let Some(audio) = &mut self.audio {
                        audio.play(false);
                    }
                    publish(self.updates, |s| {
                        s.disconnected = true;
                        s.error = Some(format!(
                            "{error}. Choose an output in Tracks or press Play to retry."
                        ));
                    });
                }
                Some(Err(error)) if self.video.is_none() => return Err(error),
                Some(Err(error)) => {
                    self.audio = None;
                    publish(self.updates, |s| {
                        s.audio_selection(None, None);
                        s.error = Some(error);
                    });
                    self.position = self.position.saturating_add(elapsed);
                }
                _ => self.position = self.position.saturating_add(elapsed),
            }
            if self.playing
                && let Some(audio) = &mut self.audio
            {
                audio.play(true);
            }
        }
        self.wall = now;

        if self.playing
            && let Loop::Range(a, b) = self.region
            && self.position >= b
        {
            self.seek(a)?;
        }

        let picture = self.tick_video()?;
        if !self.preview {
            self.publish_picture(picture);
        }
        self.update_transport();
        Ok(())
    }

    fn tick_video(&mut self) -> Result<Option<Picture>, String> {
        let Some(video) = &mut self.video else {
            return Ok(None);
        };
        for _ in 0..12 {
            if !self.playing && !self.preview {
                break;
            }
            if self.pending.is_none() && !self.eof {
                self.raw_is_displayed = false;
                self.pending = video.next()?.map(|f| f.first(self.geometry.deinterlace));
                self.eof = self.pending.is_none();
            }
            let Some(frame) = self.pending else {
                if self.displayed.is_none() {
                    return Err("FFmpeg returned no video frames".into());
                }
                if self.preview || self.duration.is_none_or(|limit| self.position >= limit) {
                    self.finish();
                }
                break;
            };
            let pts = frame.position();
            if self.preview {
                let target = if self.duration == Some(self.position) {
                    self.position.saturating_sub(Duration::from_micros(1))
                } else {
                    self.position
                };
                if !video.holds_at(frame, target)? {
                    self.pending = frame.following();
                    continue;
                }
            } else if pts > self.position {
                break;
            } else if self.displayed.is_some()
                && pacing::expired(&frame, self.position)
                && (!self.seekable || !video.holds_at(frame, self.position)?)
            {
                self.video_stats.skipped += 1;
                self.pending = frame.following();
                continue;
            }

            let picture = video.render(&frame, self.geometry)?;
            self.video_stats.rendered += 1;
            self.video_stats.lateness = if self.preview {
                Duration::ZERO
            } else {
                self.position.saturating_sub(pts)
            };
            self.displayed = Some(frame);
            self.pending = frame.following();
            self.raw_is_displayed = true;
            if self.preview {
                self.preview = false;
                self.wall = Instant::now();
                if self.duration == Some(self.position) {
                    self.finish();
                }
            }
            return Ok(Some(picture));
        }

        Ok(None)
    }

    fn finish(&mut self) {
        self.ended = true;
        self.playing = false;
        self.preview = false;
        self.position = self.duration.unwrap_or(self.position);
        if let Some(audio) = &mut self.audio {
            audio.play(false);
        }
    }

    fn update_transport(&self) {
        let state = if self.ended {
            State::Ended
        } else if self.playing {
            State::Playing
        } else {
            State::Paused
        };
        let position = self
            .duration
            .map_or(self.position, |limit| self.position.min(limit));
        let needs_update = {
            let events = self.updates.lock().unwrap();
            let snapshot = &events.snapshot;
            snapshot.state != state
                || snapshot.wants_playback != self.playing
                || (!self.playing && position != snapshot.position)
                || position.abs_diff(snapshot.position) >= Duration::from_millis(65)
        };
        if needs_update {
            publish(self.updates, |snapshot| {
                #[cfg(any(target_os = "linux", target_os = "macos"))]
                if self.playing || !position.is_zero() {
                    snapshot.stopped = false;
                }
                snapshot.video_stats = self.video_stats;
                snapshot.state = state;
                snapshot.wants_playback = self.playing;
                snapshot.position = position;
            });
        }
    }
}
