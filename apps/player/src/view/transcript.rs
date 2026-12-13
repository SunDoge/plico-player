//! On-demand local subtitle index. Reading the film must not disturb the
//! playback demuxer, block a frame or start a second network transfer.
use super::*;
use crate::ffmpeg::{Captions, Cue};
use std::{
    ffi::CString,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::JoinHandle,
};

mod export;
pub(super) use export::Srt;
mod panel;
#[cfg(test)]
mod tests;

struct Job {
    cancel: Arc<AtomicBool>,
    worker: JoinHandle<()>,
    rx: mpsc::Receiver<Result<Vec<Cue>, String>>,
}

#[derive(Default)]
pub(super) struct Transcript {
    selected: Lane,
    indices: [Index; 2],
    pending: Option<Step>,
}

struct Step {
    lane: Lane,
    revision: u64,
    at: Duration,
    forward: bool,
}

#[derive(Default)]
enum Scan {
    #[default]
    Idle,
    Reading(Job),
    Ready,
    Failed(String),
}

#[derive(Default)]
struct Index {
    revision: u64,
    scan: Scan,
    cues: Arc<Vec<Cue>>,
    query: String,
    matches: Vec<usize>,
}

fn shifted(time: Duration, delay: i32) -> Duration {
    let delta = Duration::from_millis(delay.unsigned_abs().into());
    if delay < 0 {
        time.saturating_sub(delta)
    } else {
        time.saturating_add(delta)
    }
}

impl Index {
    fn cancel(&mut self, stopping: &mut Vec<JoinHandle<()>>) {
        if let Scan::Reading(job) = &self.scan {
            job.cancel.store(true, Ordering::Relaxed);
            self.finish(Scan::Idle, stopping);
        }
    }

    fn finish(&mut self, next: Scan, stopping: &mut Vec<JoinHandle<()>>) {
        if let Scan::Reading(job) = std::mem::replace(&mut self.scan, next) {
            stopping.push(job.worker);
        }
    }

    fn start(
        &mut self,
        state: &Snapshot,
        lane: Lane,
        path: &std::path::Path,
        wake: Option<plico_desktop::WakeCallback>,
    ) -> Result<(), String> {
        let track = state
            .subtitle(lane)
            .track
            .and_then(|i| state.tracks.subtitles.get(i))
            .ok_or("Select a subtitle track first")?;
        let path = if let Some(external) = &track.external {
            external.clone()
        } else if crate::media::is_url(path) {
            return Err("Use a local subtitle file to search this stream".into());
        } else {
            CString::new(path.as_os_str().as_encoded_bytes()).map_err(|e| e.to_string())?
        };
        let index = track.index;
        let charset = track.charset;
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let token = cancel.clone();
        let worker = std::thread::Builder::new()
            .name("subtitle-index".into())
            .spawn(move || {
                let result = Captions::index(&path, index, charset, &token);
                if tx.send(result).is_ok()
                    && let Some(wake) = wake
                {
                    wake();
                }
            })
            .map_err(|e| e.to_string())?;
        self.scan = Scan::Reading(Job { worker, rx, cancel });
        Ok(())
    }

    fn filter(&mut self) {
        let needle = self.query.trim().to_lowercase();
        self.matches.clear();
        self.matches
            .extend(self.cues.iter().enumerate().filter_map(|(i, cue)| {
                (needle.is_empty() || cue.text.to_lowercase().contains(&needle)).then_some(i)
            }));
    }

    fn adjacent(
        &self,
        at: Duration,
        forward: bool,
        delay: i32,
        duration: Option<Duration>,
        filtered: bool,
    ) -> Option<Duration> {
        let indices = filtered.then_some(self.matches.as_slice());
        let start = |i: usize| {
            let index = indices.map_or(i, |rows| rows[i]);
            shifted(self.cues[index].start, delay)
        };
        let count = indices.map_or(self.cues.len(), <[usize]>::len);
        let split = |time| match indices {
            Some(rows) => rows.partition_point(|&i| shifted(self.cues[i].start, delay) < time),
            None => self
                .cues
                .partition_point(|cue| shifted(cue.start, delay) < time),
        };
        // Group simultaneous lines. A second press near the start must not
        // skip the preceding cue even when it lasts less than 300 ms.
        let next = split(at.saturating_add(Duration::from_nanos(1)));
        let target = if forward {
            if next == count {
                return None;
            }
            start(next)
        } else {
            let current = start(next.checked_sub(1)?);
            if at.saturating_sub(current) <= Duration::from_millis(300) {
                start(split(current).checked_sub(1)?)
            } else {
                current
            }
        };
        duration.is_none_or(|d| target < d).then_some(target)
    }
}

impl Transcript {
    pub(super) fn active(&self, state: &Snapshot) -> Lane {
        if state.subtitle(self.selected).track.is_some() {
            self.selected
        } else if state.primary.track.is_some() {
            Lane::Primary
        } else {
            Lane::Secondary
        }
    }

    pub(super) fn select(&mut self, lane: Lane) {
        self.selected = lane;
        self.cancel_step();
    }

    pub(super) fn step(&mut self, state: &Snapshot, at: Duration, forward: bool) {
        let lane = self.active(state);
        self.pending = Some(Step {
            lane,
            revision: state.subtitle(lane).revision,
            at,
            forward,
        });
    }

    pub(super) fn cancel_step(&mut self) {
        self.pending = None;
    }

    fn sync(&mut self, state: &Snapshot, stopping: &mut Vec<JoinHandle<()>>) -> Lane {
        let active = self.active(state);
        for lane in [Lane::Primary, Lane::Secondary] {
            let index = &mut self.indices[lane as usize];
            let revision = state.subtitle(lane).revision;
            if index.revision != revision {
                index.cancel(stopping);
                *index = Index {
                    revision,
                    ..Default::default()
                };
            } else if lane != active {
                // Keep finished indices, but only scan one media stream at a time.
                index.cancel(stopping);
            }
        }
        if self.pending.as_ref().is_some_and(|step| {
            step.lane != active || step.revision != state.subtitle(active).revision
        }) {
            self.cancel_step();
        }
        active
    }
}

impl PlayerView {
    pub(super) fn clear_transcript(&mut self) {
        for index in &mut self.transcript.indices {
            index.cancel(&mut self.stopping);
        }
        self.transcript = Transcript::default();
    }

    pub(super) fn poll_transcript(&mut self) {
        let browsing = self.panel == Some(Panel::Transcript);
        if !browsing
            && self.transcript.pending.is_none()
            && self
                .transcript
                .indices
                .iter()
                .all(|index| !matches!(index.scan, Scan::Reading(_)))
        {
            return;
        }
        let Some(playback) = &self.playback else {
            return;
        };
        let state = playback.snapshot();
        let lane = self.transcript.sync(&state, &mut self.stopping);
        let subtitle = state.subtitle(lane);
        let Some(path) = &self.path else { return };
        let t = &mut self.transcript.indices[lane as usize];
        if (browsing || self.transcript.pending.is_some())
            && matches!(t.scan, Scan::Idle)
            && subtitle.track.is_some()
            && state.seekable
        {
            if let Err(error) = t.start(&state, lane, path, self.wake.clone()) {
                t.scan = Scan::Failed(error);
            }
            self.refresh = true;
        }
        if let Scan::Reading(job) = &t.scan {
            let result = match job.rx.try_recv() {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Empty) => return,
                Err(_) => Err("Subtitle reader stopped".into()),
            };
            let next = match result {
                Ok(cues) => {
                    t.cues = Arc::new(cues);
                    t.filter();
                    Scan::Ready
                }
                Err(error) => Scan::Failed(error),
            };
            t.finish(next, &mut self.stopping);
            self.refresh = true;
        }
        if let Some(step) = self.transcript.pending.take() {
            if let Some(target) = t.adjacent(
                step.at,
                step.forward,
                subtitle.delay_ms,
                state.duration,
                false,
            ) {
                if let Some(playback) = &self.playback {
                    playback.seek(target);
                }
                self.seek_preview = None;
            } else if matches!(t.scan, Scan::Failed(_)) {
                self.panel = Some(Panel::Transcript);
            }
            self.refresh = true;
        }
    }
}
