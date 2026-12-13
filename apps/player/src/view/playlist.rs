mod files;
mod organize;
mod panel;
pub(super) mod review;
pub(super) use organize::Arrange;
pub(super) mod series;
mod shuffle;
mod subtitles;
use shuffle::Shuffle;
pub(super) mod jobs;
use super::*;
use crate::subtitles::Attachment;
use plico::{ContextMenuCommand, ContextMenuItem};
use std::collections::BTreeMap;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Repeat {
    #[default]
    Off,
    All,
    One,
}

impl Repeat {
    fn label(self) -> &'static str {
        match self {
            Self::Off => "Repeat off",
            Self::All => "Repeat all",
            Self::One => "Repeat one",
        }
    }

    pub(super) fn cycle(self) -> Self {
        match self {
            Self::Off => Self::All,
            Self::All => Self::One,
            Self::One => Self::Off,
        }
    }
}

// Freeze file order and attachment indices together for background jobs and consent.
#[derive(Default, Debug)]
pub(super) struct Batch {
    files: Vec<PathBuf>,
    subtitles: BTreeMap<usize, Vec<Attachment>>,
    loose: Vec<PathBuf>,
    missing: usize,
}

impl Batch {
    fn push(&mut self, path: PathBuf) {
        if !crate::media::is_url(&path) && crate::ffmpeg::subtitle_format(&path).is_some() {
            self.loose.push(path);
        } else {
            self.files.push(path);
        }
    }
}

impl From<Vec<PathBuf>> for Batch {
    fn from(paths: Vec<PathBuf>) -> Self {
        let mut batch = Self::default();
        for path in paths {
            batch.push(path);
        }
        batch
    }
}

#[derive(Default)]
pub(super) struct Playlist {
    pub(super) files: Vec<PathBuf>,
    pub(super) current: usize,
    pub(super) repeat: Repeat,
    shuffle: Option<Shuffle>,
    subtitles: BTreeMap<usize, Vec<Attachment>>,
    filter: organize::Filter,
    pub(super) focus_search: bool,
}

#[derive(Clone, Copy)]
pub(super) enum Edit {
    Up,
    Down,
    Next,
    Remove,
    Keep,
}

impl PlayerView {
    pub(super) fn advance_playlist(&mut self, seekable: bool) {
        use settings::AfterFile;

        let policy = self.settings.after_file;
        let repeat = self.list.replays_current();
        if !repeat && policy == AfterFile::Stop {
            return;
        }
        let Some(next) = self.list.after_end() else {
            return;
        };
        if repeat && seekable {
            // Replay the same occurrence in place. Reopening would discard
            // the user's chosen streams, subtitle offsets and video filters.
            if let Some(player) = &self.playback {
                player.set_playing(true);
            }
        } else if !repeat && policy == AfterFile::PauseNext {
            // Start paused at the usual resume point, before any audio plays.
            self.open_session(self.list.files[next].clone(), None, false, None);
        } else {
            self.select(next);
        }
    }

    pub(super) fn edit_queue(&mut self, index: usize, edit: Edit) {
        if index >= self.list.files.len() {
            return;
        }
        self.series_scan = None;
        self.list.filter.invalidate();
        let current = self.list.current;
        match edit {
            Edit::Remove => {
                self.list.files.remove(index);
                self.list
                    .remap_entries(|i| (i != index).then(|| i - usize::from(i > index)));
                if index < current {
                    self.list.current -= 1;
                } else if index == current {
                    if self.list.files.is_empty() {
                        self.stop();
                        self.path = None;
                        self.list.current = 0;
                        self.panel = None;
                        self.load_error = None;
                        self.seek_preview = None;
                        self.scrubbing = None;
                        #[cfg(target_os = "linux")]
                        {
                            self.gpu_resume = None;
                        }
                    } else {
                        let next = self
                            .list
                            .shuffle
                            .as_mut()
                            .and_then(Shuffle::replacement)
                            .unwrap_or_else(|| index.min(self.list.files.len() - 1));
                        let paused = self
                            .playback
                            .as_ref()
                            .is_some_and(|p| p.snapshot().state == State::Paused);
                        self.list.current = next;
                        let path = self.list.files[next].clone();
                        self.open(path, paused.then_some((Duration::ZERO, false)));
                    }
                }
            }
            Edit::Keep => {
                let file = self.list.files.remove(index);
                self.list.filter.clear();
                self.list.files.clear();
                self.list.files.push(file);
                self.list.remap_entries(|i| (i == index).then_some(0));
                self.list.current = 0;
                if index != current {
                    self.select(0);
                }
            }
            Edit::Up => self.list.move_to(index, index.saturating_sub(1)),
            Edit::Down => self
                .list
                .move_to(index, (index + 1).min(self.list.files.len() - 1)),
            Edit::Next if index != current => {
                if let Some(order) = &mut self.list.shuffle {
                    order.queue_next(index);
                } else {
                    self.list
                        .move_to(index, current + usize::from(index > current));
                }
            }
            Edit::Next => {}
        }
    }
}

impl Playlist {
    pub(super) fn snapshot(&self) -> Batch {
        Batch {
            files: self.files.clone(),
            subtitles: self.subtitles.clone(),
            ..Default::default()
        }
    }

    // Track the selected entry by index, even if the same path occurs twice.
    fn move_to(&mut self, from: usize, to: usize) {
        if from == to {
            return;
        }
        let path = self.files.remove(from);
        self.files.insert(to, path);
        let remap = |i: usize| {
            if i == from {
                to
            } else if from < i && i <= to {
                i - 1
            } else if to <= i && i < from {
                i + 1
            } else {
                i
            }
        };
        self.current = remap(self.current);
        self.remap_entries(|i| Some(remap(i)));
    }

    fn remap_entries(&mut self, map: impl Fn(usize) -> Option<usize>) {
        if !self.subtitles.is_empty() {
            self.subtitles = std::mem::take(&mut self.subtitles)
                .into_iter()
                .filter_map(|(i, tracks)| Some((map(i)?, tracks)))
                .collect();
        }
        if self.files.len() < 2 {
            self.shuffle = None;
        } else if let Some(order) = &mut self.shuffle {
            order.remap(map);
        }
    }

    pub(super) fn append(&mut self, files: Vec<PathBuf>) {
        let start = self.files.len();
        self.files.extend(files);
        self.filter.invalidate();
        if let Some(order) = &mut self.shuffle {
            order.append(start..self.files.len());
        }
    }

    pub(super) fn replace(&mut self, files: Vec<PathBuf>) {
        self.files = files;
        self.subtitles.clear();
        self.filter.clear();
        self.current = 0;
        if self.shuffle.is_some() {
            self.shuffle = (self.files.len() > 1).then(|| Shuffle::new(self.files.len(), 0));
        }
    }

    pub(super) fn shuffled(&self) -> bool {
        self.shuffle.is_some()
    }

    pub(super) fn toggle_shuffle(&mut self) -> bool {
        self.shuffle = (self.shuffle.is_none() && self.files.len() > 1)
            .then(|| Shuffle::new(self.files.len(), self.current));
        self.shuffle.is_some()
    }

    pub(super) fn choose(&mut self, index: usize) {
        if index != self.current
            && let Some(order) = &mut self.shuffle
        {
            order.queue_next(index);
            order.step(true, self.current, self.files.len());
        }
        self.current = index;
    }

    pub(super) fn can_step(&self, forward: bool) -> bool {
        self.files.len() > 1
            && self.shuffle.as_ref().map_or_else(
                || self.neighbor(forward).is_some(),
                |order| order.can_step(forward, self.repeat == Repeat::All),
            )
    }

    pub(super) fn step(&mut self, forward: bool) -> Option<usize> {
        if !self.can_step(forward) {
            return None;
        }
        self.current = if let Some(order) = &mut self.shuffle {
            order.step(forward, self.current, self.files.len())
        } else {
            self.neighbor(forward)?
        };
        Some(self.current)
    }

    fn neighbor(&self, forward: bool) -> Option<usize> {
        let len = self.files.len();
        if len < 2 {
            return None;
        }
        if forward && self.current + 1 < len {
            Some(self.current + 1)
        } else if !forward && self.current > 0 {
            Some(self.current - 1)
        } else if self.repeat == Repeat::All {
            Some(if forward { 0 } else { len - 1 })
        } else {
            None
        }
    }

    fn replays_current(&self) -> bool {
        self.repeat == Repeat::One || (self.repeat == Repeat::All && self.files.len() == 1)
    }

    pub(super) fn after_end(&mut self) -> Option<usize> {
        if self.replays_current() {
            Some(self.current)
        } else {
            self.step(true)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeat_one_only_affects_automatic_navigation() {
        let mut list = Playlist {
            files: vec!["one".into(), "two".into()],
            ..Default::default()
        };
        assert_eq!(list.neighbor(false), None);
        assert_eq!(list.after_end(), Some(1));
        list.current = 0;
        list.repeat = Repeat::One;
        assert_eq!(list.after_end(), Some(0));
        assert_eq!(list.neighbor(true), Some(1));
        list.current = 1;
        list.repeat = Repeat::Off;
        assert_eq!(list.after_end(), None);
        list.repeat = Repeat::All;
        assert_eq!(list.after_end(), Some(0));
        list.current = 0;
        assert_eq!(list.neighbor(false), Some(1));
        list.files.pop();
        assert_eq!(list.after_end(), Some(0));
        assert_eq!(list.neighbor(true), None);
    }
}
