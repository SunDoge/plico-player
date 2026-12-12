use std::{
    ffi::CStr,
    sync::{Mutex, mpsc},
    time::{Duration, Instant},
};

use crate::native::{Audio, VideoFrame};

use super::video::Decoder;

use super::{Command, Events, State, publish};

const TICK: Duration = Duration::from_millis(8);
const FRAME_LATENESS: Duration = Duration::from_millis(90);

struct Session<'a> {
    video: Decoder,
    audio: Option<Audio>,
    pending: Option<VideoFrame>,
    updates: &'a Mutex<Events>,
    duration: Option<Duration>,
    seekable: bool,
    playing: bool,
    muted: bool,
    position: Duration,
    wall: Instant,
    preview: bool,
    presented: bool,
    eof: bool,
    ended: bool,
}

pub(super) fn run(
    path: &CStr,
    muted: bool,
    rx: mpsc::Receiver<Command>,
    updates: &Mutex<Events>,
    #[cfg(target_os = "linux")] remote: Option<crate::gpu::RemoteVideo>,
) -> Result<(), String> {
    let video = Decoder::open(
        path,
        #[cfg(target_os = "linux")]
        remote,
    )?;
    let (audio, audio_error) = match Audio::open(path) {
        Ok(audio) => (audio, None),
        Err(error) => (None, Some(error)),
    };
    let (duration, seekable) = video.info();
    let session = Session {
        video,
        audio,
        pending: None,
        updates,
        duration,
        seekable,
        playing: true,
        muted,
        position: Duration::ZERO,
        wall: Instant::now(),
        preview: true,
        presented: false,
        eof: false,
        ended: false,
    };
    publish(updates, |snapshot| {
        snapshot.duration = duration;
        snapshot.seekable = seekable;
        snapshot.error = audio_error;
    });
    session.run(rx)
}

impl Session<'_> {
    fn run(mut self, rx: mpsc::Receiver<Command>) -> Result<(), String> {
        loop {
            match rx.try_recv() {
                Ok(command) => self.apply(command)?,
                Err(mpsc::TryRecvError::Disconnected) => return Ok(()),
                Err(mpsc::TryRecvError::Empty) => {}
            }
            self.tick()?;

            if !self.playing && !self.preview {
                match rx.recv() {
                    Ok(command) => self.apply(command)?,
                    Err(_) => return Ok(()),
                }
            } else {
                match rx.recv_timeout(TICK) {
                    Ok(command) => self.apply(command)?,
                    Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                }
            }
        }
    }

    fn apply(&mut self, command: Command) -> Result<(), String> {
        match command {
            Command::Toggle => {
                if self.ended {
                    if !self.seekable {
                        return Ok(());
                    }
                    self.seek(Duration::ZERO)?;
                }
                self.playing = !self.playing;
                self.wall = Instant::now();
                self.update_transport();
                if let Some(audio) = &mut self.audio {
                    audio.play(self.playing && self.presented && !self.preview);
                }
            }
            Command::Seek(position) if self.seekable => {
                if let Err(error) = self.seek(position) {
                    self.report(error);
                }
                self.update_transport();
            }
            Command::Seek(_) => {}
            Command::Mute(muted) => {
                if self.muted != muted {
                    self.muted = muted;
                    // Replace the short queued audio tail so mute takes effect immediately.
                    self.reposition_audio(self.position);
                }
            }
        }
        Ok(())
    }

    fn seek(&mut self, target: Duration) -> Result<(), String> {
        let target = self.duration.map_or(target, |limit| target.min(limit));
        let decode_at = if self.duration == Some(target) {
            target.saturating_sub(Duration::from_micros(1))
        } else {
            target
        };
        self.video.seek(decode_at)?;
        self.reposition_audio(target);
        self.pending = None;
        self.position = target;
        self.wall = Instant::now();
        self.preview = true;
        self.eof = false;
        self.ended = false;
        Ok(())
    }

    fn reposition_audio(&mut self, target: Duration) {
        if let Some(audio) = &mut self.audio {
            audio.play(false);
            if let Err(error) = audio.seek(target) {
                self.audio = None;
                self.report(error);
            }
        }
    }

    fn report(&self, error: String) {
        publish(self.updates, |snapshot| snapshot.error = Some(error));
    }

    fn tick(&mut self) -> Result<(), String> {
        let now = Instant::now();
        if self.playing && !self.preview {
            let elapsed = now.saturating_duration_since(self.wall);
            match self.audio.as_mut().map(|audio| audio.tick(self.muted)) {
                Some(Ok(Some(position))) => self.position = self.position.max(position),
                Some(Err(error)) => {
                    self.report(error);
                    self.audio = None;
                    self.position = self.position.saturating_add(elapsed);
                }
                _ => self.position = self.position.saturating_add(elapsed),
            }
            if let Some(audio) = &mut self.audio {
                audio.play(true);
            }
        }
        self.wall = now;

        for _ in 0..12 {
            if self.pending.is_none() && !self.eof {
                self.pending = self.video.next()?;
                self.eof = self.pending.is_none();
            }
            let Some(frame) = self.pending.as_ref() else {
                if !self.presented {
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
            } else if self.presented && self.position.saturating_sub(pts) > FRAME_LATENESS {
                self.pending = None;
                continue;
            }

            let picture = self.video.render(frame)?;
            self.pending = None;
            self.presented = true;
            if self.preview {
                self.preview = false;
                self.wall = Instant::now();
                if self.duration == Some(self.position) {
                    self.finish();
                }
            }
            publish(self.updates, |snapshot| snapshot.frame = Some(picture));
            break;
        }

        self.update_transport();
        Ok(())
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
                || position.abs_diff(snapshot.position) >= Duration::from_millis(65)
        };
        if needs_update {
            publish(self.updates, |snapshot| {
                snapshot.state = state;
                snapshot.wants_playback = self.playing;
                snapshot.position = position;
            });
        }
    }
}
