mod bulk;
pub(super) use bulk::Bulk;
mod durations;
mod files;
pub(super) use files::{is_video, media_extensions};
mod organize;
mod panel;
mod relink;
mod restore;
pub(super) mod review;
pub(super) use organize::Arrange;
pub(super) mod series;
mod shuffle;
mod subtitles;
use shuffle::Shuffle;
pub(super) mod jobs;
use super::*;
use crate::playback::{CaptionSetup, Soundtracks};
use crate::subtitles::Attachment;
use plico::{ContextMenuCommand, ContextMenuItem};
use std::collections::BTreeMap;

#[derive(Default, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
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
    languages: tracks::QueueLanguages,
    pictures: BTreeMap<usize, crate::playback::VideoSettings>,
    angles: BTreeMap<usize, crate::playback::VideoChoice>,
    captions: BTreeMap<usize, CaptionSetup>,
    audio: BTreeMap<usize, Soundtracks>,
    files: Vec<PathBuf>,
    subtitles: BTreeMap<usize, Vec<Attachment>>,
    danmaku: BTreeMap<usize, PathBuf>,
    loose: Vec<PathBuf>,
    missing: usize,
}

impl Batch {
    fn push(&mut self, path: PathBuf) {
        if files::is_xml(&path)
            || (!crate::media::is_url(&path) && crate::ffmpeg::subtitle_format(&path).is_some())
        {
            self.loose.push(path);
        } else {
            self.files.push(path);
        }
    }
}

impl From<Vec<PathBuf>> for Batch {
    fn from(paths: Vec<PathBuf>) -> Self {
        let mut batch = Self::default();
        for path in files::without_vobsub_data(paths) {
            batch.push(path);
        }
        batch
    }
}

#[derive(Clone, Default)]
pub(super) struct WebEntry {
    pub page: PathBuf,
    pub max_height: Option<u16>,
    pub title: Option<String>,
    pub audio: Option<PathBuf>,
    pub bili: Option<String>,
    pub load_danmaku: bool,
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
pub(super) struct Playlist {
    #[serde(skip)]
    durations: durations::Durations,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pictures: BTreeMap<usize, crate::playback::VideoSettings>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    angles: BTreeMap<usize, crate::playback::VideoChoice>,
    #[serde(default)]
    captions: BTreeMap<usize, CaptionSetup>,
    #[serde(default)]
    audio: BTreeMap<usize, Soundtracks>,
    pub(super) files: Vec<PathBuf>,
    pub(super) current: usize,
    pub(super) repeat: Repeat,
    #[serde(default)]
    pub(super) languages: tracks::QueueLanguages,
    shuffle: Option<Shuffle>,
    #[serde(skip)]
    pub(super) web: BTreeMap<usize, WebEntry>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) danmaku: BTreeMap<usize, PathBuf>,
    subtitles: BTreeMap<usize, Vec<Attachment>>,
    #[serde(skip)]
    filter: organize::Filter,
    #[serde(skip)]
    pub(super) selection: Option<std::collections::BTreeSet<usize>>,
    #[serde(skip)]
    pub(super) focus_search: bool,
}

#[derive(Clone, Copy)]
pub(super) enum Edit {
    MoveTo(usize),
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
        } else if repeat {
            self.select(next);
        } else {
            // Bound failure recovery even if repeat-all wraps or shuffle reshuffles.
            self.open_next(next, self.list.files.len().saturating_sub(1));
        }
    }

    fn open_next(&mut self, next: usize, remaining: usize) {
        let playing = self.settings.after_file == settings::AfterFile::PlayNext;
        self.open_session(self.list.files[next].clone(), None, playing, None);
        if self.settings.skip_unreadable {
            self.auto_skips_left = remaining;
        }
    }

    pub(super) fn skip_unreadable(&mut self, state: &Snapshot) {
        let remaining = std::mem::take(&mut self.auto_skips_left);
        if remaining == 0
            || !state.input_open_failed
            || !self.settings.skip_unreadable
            || self.settings.after_file == settings::AfterFile::Stop
            || self.list.replays_current()
            || !self
                .path
                .as_deref()
                .is_some_and(|path| !crate::media::is_url(path) && self.list.current_matches(path))
        {
            return;
        }
        if let Some(next) = self.list.step(true) {
            self.open_next(next, remaining - 1);
            self.feedback = Some(crate::playback::Feedback::SkippedFile);
        }
    }

    fn replace_removed(&mut self, index: usize) {
        if self.list.files.is_empty() {
            self.clear_playlist_session();
            self.list.languages = Default::default();
            self.stop();
            self.path = None;
            self.danmaku.clear();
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
                    self.replace_removed(index);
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
            Edit::MoveTo(to) => self.list.move_to(index, to.min(self.list.files.len() - 1)),
            Edit::Up => self.list.move_to(index, index.saturating_sub(1)),
            Edit::Down => self
                .list
                .move_to(index, (index + 1).min(self.list.files.len() - 1)),
            Edit::Next if index != current => {
                if let Some(order) = &mut self.list.shuffle {
                    order.queue_next(index);
                    self.list.durations.changed_order();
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
    pub(super) fn current_angle(
        &self,
        path: &std::path::Path,
    ) -> Option<crate::playback::VideoChoice> {
        if !self.current_matches(path) || crate::media::is_url(path) {
            return None;
        }
        self.angles.get(&self.current).cloned()
    }

    pub(super) fn remember_angle(&mut self, tracks: &crate::ffmpeg::Tracks) {
        if self
            .files
            .get(self.current)
            .is_some_and(|p| !crate::media::is_url(p))
            && let Some(choice) = crate::playback::VideoChoice::capture(tracks)
        {
            self.angles.insert(self.current, choice);
        }
    }

    pub(super) fn current_picture(&self) -> crate::playback::VideoSettings {
        self.pictures
            .get(&self.current)
            .copied()
            .unwrap_or_default()
    }

    pub(super) fn remember_picture(&mut self, geometry: crate::playback::VideoSettings) {
        if geometry == Default::default() {
            self.pictures.remove(&self.current);
        } else if self
            .files
            .get(self.current)
            .is_some_and(|p| !crate::media::is_url(p))
        {
            self.pictures.insert(self.current, geometry);
        }
    }

    pub(super) fn current_captions(&self) -> CaptionSetup {
        self.captions
            .get(&self.current)
            .cloned()
            .unwrap_or_default()
    }

    pub(super) fn remember_captions(&mut self, snapshot: &Snapshot, changed: [bool; 2]) {
        if self
            .files
            .get(self.current)
            .is_some_and(|p| !crate::media::is_url(p))
        {
            self.captions
                .entry(self.current)
                .or_default()
                .update(snapshot, changed);
        }
    }

    // A retry uses the absolute playback path, even if the original queue
    // was built from relative command-line arguments.
    pub(super) fn current_matches(&self, path: &std::path::Path) -> bool {
        self.files.get(self.current).is_some_and(|current| {
            current == path
                || (!crate::media::is_url(current)
                    && std::path::absolute(current).is_ok_and(|p| p == path))
        })
    }

    pub(super) fn current_soundtracks(&self, path: &std::path::Path) -> Option<Soundtracks> {
        self.audio
            .get(&self.current)
            .filter(|_| self.current_matches(path))
            .cloned()
    }

    pub(super) fn remember_audio(&mut self, snapshot: &Snapshot) {
        if self
            .files
            .get(self.current)
            .is_some_and(|p| !crate::media::is_url(p))
            && let Some(saved) = Soundtracks::capture(snapshot)
        {
            self.audio.insert(self.current, saved);
        }
    }

    pub(super) fn current_web(&self) -> Option<&WebEntry> {
        self.web
            .get(&self.current)
            .filter(|entry| crate::media::is_url(&entry.page))
    }

    pub(super) fn replace_stream(&mut self, path: PathBuf, entry: WebEntry) {
        self.durations.stop();
        self.durations.values.remove(&self.current);
        self.files[self.current] = path;
        self.web.insert(self.current, entry);
        self.filter.invalidate();
    }

    pub(super) fn snapshot(&self) -> Batch {
        Batch {
            languages: self.languages,
            files: self.files.clone(),
            pictures: self.pictures.clone(),
            angles: self.angles.clone(),
            captions: self.captions.clone(),
            audio: self.audio.clone(),
            subtitles: self.subtitles.clone(),
            danmaku: self.danmaku.clone(),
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
        self.selection = None;
        fn remap<T>(items: &mut BTreeMap<usize, T>, map: &impl Fn(usize) -> Option<usize>) {
            if !items.is_empty() {
                *items = std::mem::take(items)
                    .into_iter()
                    .filter_map(|(i, item)| Some((map(i)?, item)))
                    .collect();
            }
        }
        self.durations.stop();
        remap(&mut self.durations.values, &map);
        remap(&mut self.web, &map);
        remap(&mut self.pictures, &map);
        remap(&mut self.angles, &map);
        remap(&mut self.captions, &map);
        remap(&mut self.audio, &map);
        remap(&mut self.subtitles, &map);
        remap(&mut self.danmaku, &map);
        if self.files.len() < 2 {
            self.shuffle = None;
        } else if let Some(order) = &mut self.shuffle {
            order.remap(map);
        }
    }

    pub(super) fn append(&mut self, files: Vec<PathBuf>) {
        let start = self.files.len();
        self.files.extend(files);
        self.durations.changed_order();
        self.filter.invalidate();
        if let Some(order) = &mut self.shuffle {
            order.append(start..self.files.len());
        }
    }

    pub(super) fn replace(&mut self, files: Vec<PathBuf>) {
        self.languages = Default::default();
        self.selection = None;
        self.files = files;
        self.subtitles.clear();
        self.danmaku.clear();
        self.web.clear();
        self.audio.clear();
        self.captions.clear();
        self.pictures.clear();
        self.angles.clear();
        self.durations = Default::default();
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
        self.durations.changed_order();
        self.shuffle = (self.shuffle.is_none() && self.files.len() > 1)
            .then(|| Shuffle::new(self.files.len(), self.current));
        self.shuffle.is_some()
    }

    pub(super) fn choose(&mut self, index: usize) {
        self.durations.changed_order();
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
        self.durations.changed_order();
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

#[cfg(test)]
mod recovery;
