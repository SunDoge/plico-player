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
mod pacing;
#[cfg(target_os = "linux")]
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
    #[cfg(target_os = "linux")]
    hardware_decode: bool,
    source: ffmpeg::Source<'a>,
    shared: Option<ffmpeg::SharedInput>,
    stepped: bool,
    tracks: Arc<Tracks>,
    audio_language: crate::language::Language,
    captions: [subtitles::Reader; 2],
    caption_style: crate::subtitles::Style,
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
    let gain = start.gain;
    let input = ffmpeg::Input::from_source(source)?;
    let mut tracks = input.tracks();
    let (duration, seekable) = input.info();
    let (video, input, shared) = if source.io.is_some() && tracks.has_video {
        // Never perform network I/O on the window thread's Vulkan queue.
        // Network variants can be adaptive renditions. Only expose the
        // stream subscribed to by the shared packet queue as a video track.
        tracks
            .videos
            .retain(|v| Some(v.index) == tracks.video_index);
        let shared = ffmpeg::SharedInput::new(input, &tracks);
        let video = Decoder::Software(crate::native::Video::from_decoder(
            shared.video()?,
            start.render_context.clone(),
        ));
        (Some(video), None, Some(shared))
    } else {
        let video = if tracks.has_video {
            Some(Decoder::open(
                source.path,
                tracks.video_index.unwrap_or(-1),
                start.render_context.clone(),
                #[cfg(target_os = "linux")]
                remote.clone().filter(|_| start.hardware_decode),
            )?)
        } else {
            None
        };
        if source.io.is_none() {
            tracks.discover(file);
        }
        (video, Some(input), None)
    };
    let retry = start.retry.as_deref();
    let preferred = tracks.preferred_audio(start.languages.audio);
    let selected = if let Some(saved) = retry {
        saved.restore_files(&mut tracks, seekable);
        saved.audio(&tracks, preferred)
    } else {
        preferred
    };
    // Negative IDs are local audio files, never indices in the network input.
    let (selected_audio, audio) = open_audio(
        input,
        shared.as_ref(),
        source,
        selected.filter(|i| *i >= 0),
        tracks.default_audio,
    );
    // Register every queued path, but only open the last playable track per lane.
    // Resolve explicit secondary choices before any automatic primary selection.
    let mut queued = [Vec::new(), Vec::new()];
    if retry.is_none() {
        for attachment in start.attachments {
            if let Ok(index) = tracks.attach(&attachment.file) {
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
    if let Some(output) = &mut audio {
        output.set_equalizer(start.equalizer);
        output.set_gain(gain);
        output.set_mix(start.mix);
    }
    let disconnected = audio.as_ref().is_some_and(Audio::disconnected);
    let mut session = Session {
        shared,
        output: start.output,
        stepped: false,
        source,
        speed: Speed::NORMAL,
        gain,
        mix: start.mix,
        equalizer: start.equalizer,
        captions: Default::default(),
        caption_style: Default::default(),
        audio_delay_ms: 0,
        tracks: tracks.clone(),
        audio_language: start.languages.audio,
        video,
        render_context: start.render_context,
        #[cfg(target_os = "linux")]
        remote,
        #[cfg(target_os = "linux")]
        hardware_decode: start.hardware_decode,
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
        geometry: retry.map(|r| r.geometry).unwrap_or_default(),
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
        snapshot.audio = session.audio.as_ref().and(selected_audio);
        snapshot.duration = duration;
        snapshot.seekable = seekable;
        snapshot.error = audio_error;
    });
    if let Some(saved) = retry {
        if let Some(id) = selected.filter(|i| *i < 0) {
            session.apply(Command::Audio(Some(id)))?;
        }
        if saved.audio_delay != 0 {
            session.apply(Command::AudioDelay(Some(saved.audio_delay)))?;
        }
        for lane in [Lane::Primary, Lane::Secondary] {
            session.adjust_delay(lane, Some(saved.delays[lane as usize]));
            if let Some(index) = saved.subtitle(lane, &tracks) {
                session.select_subtitle(lane, Some(index));
            }
        }
    } else {
        session.initial_subtitles(queued, start.languages, start.auto_subtitles);
    }
    if seekable && !start.position.is_zero() && duration.is_none_or(|d| start.position < d) {
        session.apply(Command::Seek(start.position))?;
    }
    if start.speed != Speed::NORMAL {
        session.apply(Command::Speed(start.speed))?;
    }
    session.run(rx)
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

impl Session<'_> {
    fn run(mut self, rx: mpsc::Receiver<Command>) -> Result<(), String> {
        #[cfg(target_os = "linux")]
        let mut power = power::PlaybackPower::default();
        loop {
            match rx.try_recv() {
                Ok(command) => self.receive(command, &rx)?,
                Err(mpsc::TryRecvError::Disconnected) => return Ok(()),
                Err(mpsc::TryRecvError::Empty) => {}
            }
            self.tick()?;
            #[cfg(target_os = "linux")]
            power.update(self.playing, self.video.is_some());

            if !self.playing
                && !self.preview
                && !self.captions.iter().any(|c| c.needs_data(self.position))
            {
                match rx.recv() {
                    Ok(command) => self.receive(command, &rx)?,
                    Err(_) => return Ok(()),
                }
            } else {
                let wait = self.next_wait();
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

    fn apply(&mut self, command: Command) -> Result<(), String> {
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
                #[cfg(target_os = "linux")]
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
            Command::Seek(position) if self.seekable => {
                if let Err(error) = self.seek(position) {
                    self.report(error);
                }
                self.update_transport();
            }
            Command::Seek(_) => {}
            Command::Output(id) => {
                if let Err(error) = self.switch_output(id) {
                    self.report(error);
                }
            }
            #[cfg(target_os = "linux")]
            Command::HardwareDecode(enabled) => {
                self.hardware_decode = enabled;
                if self.seekable
                    && self.source.io.is_none()
                    && self.remote.is_some()
                    && let Some(index) = self.tracks.video_index
                    && matches!(self.video, Some(Decoder::Vulkan(_))) != enabled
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
            Command::Audio(index) => match self.switch_audio(index) {
                Ok(()) => publish(self.updates, |s| {
                    s.audio = index;
                    s.disconnected = self.audio.as_ref().is_some_and(Audio::disconnected);
                    s.error = None;
                }),
                Err(e) => self.report(e),
            },
            Command::CaptionStyle(style) => self.caption_style = style,
            Command::AttachAudio(path) => match self.attach_audio(&path) {
                Ok(index) => publish(self.updates, |s| {
                    s.tracks = self.tracks.clone();
                    s.audio = Some(index);
                    s.error = None;
                }),
                Err(e) => self.report(e),
            },
            Command::Attach(track) => match self.attach_subtitle(track.lane, &track.file) {
                Ok(()) => super::publish_event(self.updates, |events| events.attached.push(track)),
                Err(e) => self.report(e),
            },
            Command::Charset(lane, track, charset) => self.change_charset(lane, track, charset),
            Command::Subtitle(lane, index) => self.select_subtitle(lane, index),
            Command::CycleSubtitle => {
                let next = self
                    .updates
                    .lock()
                    .unwrap()
                    .snapshot
                    .primary
                    .track
                    .map_or(0, |i| i + 1);
                self.next_subtitle_from(next);
            }
            Command::AudioDelay(delta) => {
                if self.seekable && self.video.is_some() && self.audio.is_some() {
                    let delay = super::audio_offset(self.audio_delay_ms, delta);
                    if delay != self.audio_delay_ms {
                        match self.retime_audio(self.speed, delay, None) {
                            Ok(()) => {
                                self.audio_delay_ms = delay;
                                publish(self.updates, |s| s.audio_delay_ms = delay);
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
                delay_ms,
            } => self.sync_subtitle(lane, revision, delay_ms),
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
        self.align_streams(target)?;
        self.position = target;
        self.wall = Instant::now();
        self.ended = false;
        #[cfg(target_os = "linux")]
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
                        s.audio = None;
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
                self.pending = video.next()?;
                self.eof = self.pending.is_none();
            }
            let Some(frame) = self.pending.as_ref() else {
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
                let at_end = self.duration == Some(self.position);
                if frame.ends_at() < self.position || (!at_end && frame.ends_at() == self.position)
                {
                    self.pending = None;
                    continue;
                }
            } else if pts > self.position {
                break;
            } else if self.displayed.is_some() && pacing::expired(frame, self.position) {
                self.video_stats.skipped += 1;
                self.pending = None;
                continue;
            }

            let picture = video.render(frame, self.geometry)?;
            self.video_stats.rendered += 1;
            self.video_stats.lateness = if self.preview {
                Duration::ZERO
            } else {
                self.position.saturating_sub(pts)
            };
            self.displayed = self.pending.take();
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
                #[cfg(target_os = "linux")]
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
