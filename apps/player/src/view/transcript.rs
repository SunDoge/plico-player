//! A separate reader indexes subtitles on demand. Only explicit confirmation
//! for the current track revision may start a network scan.
use super::*;
use crate::ffmpeg::{Captions, Cue, Source, StreamIo};
use crate::subtitles::{Mark, Timing};
use std::{
    ffi::CString,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::JoinHandle,
};

mod ass;
mod export;
pub(super) use export::Srt;
mod panel;
#[cfg(test)]
mod tests;

struct Job {
    network: Option<Arc<StreamIo>>,
    cancel: Arc<AtomicBool>,
    worker: JoinHandle<()>,
    rx: mpsc::Receiver<Result<crate::ffmpeg::Indexed, String>>,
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
    Confirm(Option<String>),
    Requested,
    Reading(Job),
    Ready,
    Failed(String),
}

#[derive(Default)]
struct Index {
    track: Option<usize>,
    revision: u64,
    scan: Scan,
    cues: Arc<Vec<Cue>>,
    script: Option<Arc<crate::ffmpeg::AssScript>>,
    query: String,
    matches: Vec<usize>,
    calibration: Calibration,
}

mod calibration;
use calibration::Calibration;

impl Index {
    fn cancel(&mut self, stopping: &mut Vec<JoinHandle<()>>) {
        if let Scan::Reading(job) = &self.scan {
            job.cancel.store(true, Ordering::Relaxed);
            if let Some(io) = &job.network {
                io.cancel();
            }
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
        let remote = track.external.is_none() && crate::media::is_url(path);
        if remote && !matches!(self.scan, Scan::Requested) {
            self.scan = Scan::Confirm(None);
            return Ok(());
        }
        let network = remote.then(|| Arc::new(StreamIo::new(|_| {})));
        let io = network.clone();
        let download = track.download.clone();
        let path = if let Some(external) = &track.external {
            external.clone()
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
                let _keep_download = download;
                let result = Captions::index_source(
                    Source {
                        path: &path,
                        io: io.as_ref(),
                    },
                    index,
                    charset,
                    &token,
                );
                if tx.send(result).is_ok()
                    && let Some(wake) = wake
                {
                    wake();
                }
            })
            .map_err(|e| e.to_string())?;
        self.scan = Scan::Reading(Job {
            worker,
            rx,
            cancel,
            network,
        });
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
        timing: Timing,
        duration: Option<Duration>,
        filtered: bool,
    ) -> Option<Duration> {
        let indices = filtered.then_some(self.matches.as_slice());
        let start = |i: usize| {
            let index = indices.map_or(i, |rows| rows[i]);
            timing.media(self.cues[index].start)
        };
        let count = indices.map_or(self.cues.len(), <[usize]>::len);
        let split = |time| match indices {
            Some(rows) => rows.partition_point(|&i| timing.media(self.cues[i].start) < time),
            None => self
                .cues
                .partition_point(|cue| timing.media(cue.start) < time),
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
        // Keep a completed index and its search query with the reader, even
        // when a subsequent track change arrived before the next UI frame.
        if (state.primary.revision != 0 && state.primary.revision == self.indices[1].revision)
            || (state.secondary.revision != 0
                && state.secondary.revision == self.indices[0].revision)
        {
            self.indices.swap(0, 1);
        }
        let active = self.active(state);
        for lane in [Lane::Primary, Lane::Secondary] {
            let index = &mut self.indices[lane as usize];
            let revision = state.subtitle(lane).revision;
            if index.revision != revision {
                index.cancel(stopping);
                let track = state.subtitle(lane).track;
                let query = if track.is_some() && index.track == track {
                    std::mem::take(&mut index.query)
                } else {
                    String::new()
                };
                *index = Index {
                    track,
                    query,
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
        if let Scan::Reading(job) = &t.scan
            && job.network.is_some()
            && (!browsing || job.cancel.load(Ordering::Relaxed))
        {
            t.cancel(&mut self.stopping);
            t.scan = Scan::Confirm(None);
            self.transcript.cancel_step();
            self.refresh = true;
            return;
        }
        if (browsing || self.transcript.pending.is_some())
            && matches!(t.scan, Scan::Idle | Scan::Requested)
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
                Ok(index) => {
                    t.script = index.script.map(Arc::new);
                    t.cues = Arc::new(index.cues);
                    t.filter();
                    Scan::Ready
                }
                Err(error) if job.network.is_some() => Scan::Confirm(Some(error)),
                Err(error) => Scan::Failed(error),
            };
            t.finish(next, &mut self.stopping);
            self.refresh = true;
        }
        if let Some(step) = self.transcript.pending.take() {
            if let Some(target) = t.adjacent(
                step.at,
                step.forward,
                subtitle.timing,
                state.duration,
                false,
            ) {
                if let Some(playback) = &self.playback {
                    playback.seek(target);
                }
                self.seek_preview = None;
            } else if matches!(t.scan, Scan::Failed(_) | Scan::Confirm(_)) {
                self.panel = Some(Panel::Transcript);
            }
            self.refresh = true;
        }
    }
}
