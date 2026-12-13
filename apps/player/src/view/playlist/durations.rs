//! Read local durations only while the queue is open. Keep one bounded batch
//! outstanding, so closing or editing a huge queue doesn't leave a backlog.
use super::*;
use std::{
    ffi::CString,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};

const BATCH: usize = 16;

#[derive(Default)]
pub(super) struct Durations {
    pub(super) values: BTreeMap<usize, Option<Duration>>,
    cursor: usize,
    reader: Option<Reader>,
    summary: Option<Summary>,
    failed: bool,
}

struct Reader {
    cancel: Arc<AtomicBool>,
    jobs: mpsc::Sender<Vec<(usize, PathBuf)>>,
    results: mpsc::Receiver<(usize, Option<Duration>)>,
    outstanding: usize,
}

impl Drop for Reader {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

fn probe(path: &Path) -> Option<Duration> {
    if crate::media::is_url(path) || !files::media(path) || !path.is_file() {
        return None;
    }
    let absolute = std::path::absolute(path).ok()?;
    let file = CString::new(absolute.as_os_str().as_encoded_bytes()).ok()?;
    let input = crate::ffmpeg::Input::from_source(crate::ffmpeg::Source::local(&file)).ok()?;
    input.info().0.filter(|d| !d.is_zero())
}

impl Reader {
    fn new(wake: plico_desktop::WakeCallback) -> Option<Self> {
        let (jobs, rx) = mpsc::channel::<Vec<(usize, PathBuf)>>();
        let (tx, results) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        std::thread::Builder::new()
            .name("playlist-durations".into())
            .spawn(move || {
                let mut cache = std::collections::HashMap::new();
                for batch in rx {
                    let mut notify = std::time::Instant::now();
                    for (i, path) in batch {
                        if stop.load(Ordering::Relaxed) {
                            return;
                        }
                        let duration = *cache.entry(path).or_insert_with_key(|p| probe(p));
                        if tx.send((i, duration)).is_err() {
                            return;
                        }
                        if notify.elapsed() >= Duration::from_millis(120) {
                            wake();
                            notify = std::time::Instant::now();
                        }
                    }
                    wake();
                }
            })
            .ok()?;
        Some(Self {
            cancel,
            jobs,
            results,
            outstanding: 0,
        })
    }
}

#[derive(Clone, Copy)]
struct Summary {
    current: usize,
    total: Duration,
    remaining: Option<Duration>,
    unknown: usize,
    resume: Option<(u64, Duration)>,
}

impl Summary {
    // Queue edits already invalidate the whole summary. A checkpoint only
    // invalidates the projected skip, leaving the full duration sum intact.
    fn skipped<'a>(
        &mut self,
        history: &'a crate::history::History,
        playing: &'a Path,
        upcoming: &mut dyn Iterator<Item = (&'a Path, Duration)>,
    ) -> Duration {
        let revision = history.revision();
        if let Some((cached, skipped)) = self.resume
            && cached == revision
        {
            return skipped;
        }
        let skipped = history.upcoming_skip(playing, upcoming);
        self.resume = Some((revision, skipped));
        skipped
    }
}

impl Durations {
    pub(super) fn stop(&mut self) {
        self.reader = None;
        self.cursor = 0;
        self.failed = false;
        self.summary = None;
    }

    pub(super) fn changed_order(&mut self) {
        self.summary = None;
    }

    fn poll(&mut self) -> bool {
        let Some(reader) = &mut self.reader else {
            return false;
        };
        let mut changed = false;
        while let Ok((i, value)) = reader.results.try_recv() {
            reader.outstanding -= 1;
            self.values.entry(i).or_insert(value);
            changed = true;
        }
        if changed {
            self.summary = None;
        }
        changed
    }

    fn schedule(&mut self, files: &[PathBuf], wake: &plico_desktop::WakeCallback) {
        if self.values.len() == files.len() {
            self.reader = None;
            return;
        }
        if self.failed
            || self.reader.as_ref().is_some_and(|r| r.outstanding != 0)
            || self.cursor >= files.len()
        {
            return;
        }
        let mut batch = Vec::with_capacity(BATCH);
        while self.cursor < files.len() && batch.len() < BATCH {
            let i = self.cursor;
            self.cursor += 1;
            if !self.values.contains_key(&i) {
                batch.push((i, files[i].clone()));
            }
        }
        if batch.is_empty() {
            return;
        }
        if self.reader.is_none() {
            self.reader = Reader::new(wake.clone());
        }
        if let Some(reader) = &mut self.reader {
            reader.outstanding = batch.len();
            if reader.jobs.send(batch).is_ok() {
                return;
            }
        }
        self.reader = None;
        self.failed = true;
    }

    pub(super) fn summary(
        &mut self,
        files: &[PathBuf],
        current: usize,
        shuffle: Option<&Shuffle>,
        position: Duration,
        history: Option<&crate::history::History>,
    ) -> String {
        let len = files.len();
        if self.values.len() != len {
            if self.failed {
                return "Could not read durations".into();
            }
            return format!("Reading durations · {} / {len}", self.values.len());
        }
        if self.summary.is_none_or(|s| s.current != current) {
            let mut total = Duration::ZERO;
            let mut unknown = 0;
            let mut left = Duration::ZERO;
            for (&i, value) in &self.values {
                if let Some(d) = value {
                    total = total.saturating_add(*d);
                    if i == current || (shuffle.is_none() && i > current) {
                        left = left.saturating_add(*d);
                    }
                } else {
                    unknown += 1;
                }
            }
            let remaining = if let Some(order) = shuffle {
                order.upcoming().try_fold(left, |sum, i| {
                    self.values
                        .get(&i)
                        .copied()
                        .flatten()
                        .map(|d| sum.saturating_add(d))
                })
            } else {
                Some(left)
            };
            self.summary = Some(Summary {
                current,
                total,
                remaining,
                unknown,
                resume: None,
            });
        }
        let summary = self.summary.as_mut().unwrap();
        let skipped = match (summary.unknown, history, files.get(current)) {
            (0, Some(history), Some(playing)) => {
                let indices: &mut dyn Iterator<Item = usize> = match shuffle {
                    Some(order) => &mut order.upcoming(),
                    None => &mut (current + 1..len),
                };
                let mut upcoming = indices.filter_map(|i| {
                    let path = files.get(i)?.as_path();
                    let duration = self.values.get(&i).copied().flatten()?;
                    Some((path, duration))
                });
                summary.skipped(history, playing, &mut upcoming)
            }
            _ => Duration::ZERO,
        };
        let Summary {
            total,
            remaining,
            unknown,
            ..
        } = *summary;
        let total = if unknown == 0 {
            format!("{} total", clock_text(total))
        } else if unknown == len {
            return "Duration unavailable".into();
        } else {
            format!("{} known · {unknown} unknown", clock_text(total))
        };
        match remaining {
            Some(left) if unknown == 0 => format!(
                "{total} · {} left",
                clock_text(left.saturating_sub(position).saturating_sub(skipped))
            ),
            _ => total,
        }
    }
}

impl PlayerView {
    pub(in crate::view) fn schedule_durations(&mut self) -> bool {
        let times = &mut self.list.durations;
        let failed = times.failed;
        if self.panel != Some(Panel::Playlist) {
            if times.reader.is_some() || times.failed {
                times.stop();
            }
        } else if let Some(wake) = &self.wake {
            times.schedule(&self.list.files, wake);
        }
        failed != times.failed
    }

    pub(in crate::view) fn poll_durations(&mut self) -> bool {
        self.list.durations.poll()
    }
}

impl Playlist {
    pub(in crate::view) fn observe_duration(&mut self, duration: Duration) {
        if self.current < self.files.len()
            && !duration.is_zero()
            && self.durations.values.get(&self.current) != Some(&Some(duration))
        {
            self.durations.values.insert(self.current, Some(duration));
            self.durations.summary = None;
        }
    }
}

#[cfg(test)]
mod tests;
