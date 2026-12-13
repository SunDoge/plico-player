use crate::playback::{CaptionSetup, Soundtracks, VideoChoice};
use crate::preferences::Writer;
use crate::subtitles::Attachment;
use plico_platform::preferences::Preferences;
use std::collections::BTreeMap;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

const KEY: &str = "recent-v1";
const LIMIT: usize = 50;

// Absolute file name, resume point and last known duration, in milliseconds.
type Entry = (PathBuf, u64, u64);
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct Choices {
    pub captions: CaptionSetup,
    pub subtitles: Vec<Attachment>,
    pub audio: Option<Soundtracks>,
    pub angle: Option<VideoChoice>,
}

// Keep reading the original two-element recent-v1 array. One write keeps
// track paths and their owning entries together on forget, clear and eviction.
#[derive(serde::Serialize, serde::Deserialize)]
struct Records(
    bool,
    Vec<Entry>,
    #[serde(default)] BTreeMap<PathBuf, Choices>,
);

#[derive(Default)]
pub(crate) struct History {
    entries: Vec<Entry>,
    choices: BTreeMap<PathBuf, Choices>,
    enabled: bool,
    writer: Option<Writer<Records>>,
    suppressed: bool,
    revision: u64,
}

impl History {
    pub(crate) fn from_store(store: Preferences) -> Self {
        let Records(enabled, mut entries, mut choices) = store
            .get(KEY)
            .unwrap_or_else(|| Records(true, Vec::new(), BTreeMap::new()));
        entries.truncate(LIMIT);
        if !enabled {
            entries.clear();
        }
        choices.retain(|path, _| entries.iter().any(|entry| &entry.0 == path));
        Self {
            choices,
            enabled,
            entries,
            writer: Writer::new(store, KEY, Duration::ZERO),
            suppressed: false,
            revision: 0,
        }
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn choices(&self, path: &Path) -> Option<&Choices> {
        self.choices.get(path)
    }

    pub fn set_choices(&mut self, path: &Path, choices: Choices) {
        if self.enabled && !self.suppressed && self.entries.iter().any(|entry| entry.0 == path) {
            self.choices.insert(path.to_owned(), choices);
            self.persist();
        }
    }

    pub fn begin(&mut self, path: &Path) -> Duration {
        self.start_recording();
        self.resume_point(path)
    }

    pub fn start_recording(&mut self) {
        if self.suppressed {
            self.revision += 1;
            self.suppressed = false;
        }
    }

    pub fn resume_point(&self, path: &Path) -> Duration {
        self.entries
            .iter()
            .find(|e| e.0 == path)
            .map_or(Duration::ZERO, |e| Duration::from_millis(e.1))
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Estimate how much an uninterrupted pass skips by resuming. Each
    /// completed local file moves to the front of Recent with a zero offset,
    /// so a duplicate can only consume a saved point once. Stop when no
    /// remaining point can survive the history limit.
    pub fn upcoming_skip<'a>(
        &'a self,
        current: &'a Path,
        upcoming: &mut dyn Iterator<Item = (&'a Path, Duration)>,
    ) -> Duration {
        if !self
            .entries
            .iter()
            .any(|entry| entry.1 != 0 && entry.0 != current)
        {
            return Duration::ZERO;
        }
        let mut recent: Vec<_> = self
            .entries
            .iter()
            .map(|(path, ms, _)| (path.as_path(), Duration::from_millis(*ms)))
            .collect();
        let mut skipped = Duration::ZERO;
        let mut completed = std::collections::HashSet::new();
        let playing = (!self.suppressed).then_some((current, Duration::ZERO));
        for (path, length) in playing.into_iter().chain(upcoming) {
            if !path.is_absolute() || path.to_str().is_none() || !completed.insert(path) {
                continue;
            }
            if let Some(index) = recent.iter().position(|&(name, _)| name == path) {
                let (_, at) = recent.remove(index);
                // Like the decoder, start from zero if a replacement file is shorter.
                if at < length {
                    skipped = skipped.saturating_add(at);
                }
            }
            recent.truncate(LIMIT - completed.len());
            while recent.last().is_some_and(|(_, at)| at.is_zero()) {
                recent.pop();
            }
            if recent.is_empty() {
                break;
            }
        }
        skipped
    }

    pub fn remember(&mut self, path: &Path, position: Duration, duration: Duration, ended: bool) {
        if !self.enabled || self.suppressed || !path.is_absolute() || path.to_str().is_none() {
            return;
        }
        let resume = if ended
            || position < Duration::from_secs(3)
            || duration.saturating_sub(position) <= Duration::from_secs(3)
        {
            0
        } else {
            position.as_millis() as u64
        };
        if self
            .entries
            .first()
            .is_some_and(|e| e.0 == path && e.1 == resume && e.2 == duration.as_millis() as u64)
        {
            return;
        }
        self.revision += 1;
        self.entries.retain(|e| e.0 != path);
        self.entries
            .insert(0, (path.to_owned(), resume, duration.as_millis() as u64));
        if self.entries.len() > LIMIT
            && let Some((evicted, ..)) = self.entries.pop()
        {
            self.choices.remove(&evicted);
        }
        self.persist();
    }

    pub fn forget(&mut self, path: &Path, playing: Option<&Path>) {
        let Some(index) = self.entries.iter().position(|entry| entry.0 == path) else {
            return;
        };
        self.revision += 1;
        self.entries.remove(index);
        self.choices.remove(path);
        // Only a new playback session may put this file back into Recent.
        self.suppressed |= playing == Some(path);
        self.persist();
    }

    pub fn clear(&mut self) {
        self.revision += 1;
        self.entries.clear();
        self.choices.clear();
        // Closing the currently playing video must not undo Clear.
        self.suppressed = true;
        self.persist();
    }

    pub fn toggle(&mut self) {
        self.enabled = !self.enabled;
        if self.enabled {
            self.suppressed = false;
            self.persist();
        } else {
            self.clear();
        }
    }

    fn persist(&self) {
        if let Some(writer) = &self.writer {
            writer.save(Records(
                self.enabled,
                self.entries.clone(),
                self.choices.clone(),
            ));
        }
    }
}

#[test]
fn history_roundtrip_completion_and_privacy() {
    use plico_platform::app_dirs::AppDirectories;
    let root = std::env::temp_dir().join(format!("plico-player-history-{}", std::process::id()));
    let dirs = AppDirectories::isolated(&root, &root);
    let open = || History::from_store(Preferences::new(&dirs));
    let file = root.join("映画.mkv");
    let at = Duration::from_millis(7521);
    let length = Duration::from_secs(60);
    let mut history = open();
    history.remember(&file, at, length, false);
    drop(history);
    let mut history = open();
    assert_eq!(history.begin(&file), at);
    history.remember(&file, length, length, true);
    assert_eq!(history.begin(&file), Duration::ZERO);
    assert_eq!(history.entries().len(), 1);
    history.clear();
    history.remember(&file, at, length, false);
    assert!(history.entries().is_empty());
    history.toggle();
    drop(history);
    let history = open();
    assert!(!history.enabled());
    assert!(history.entries().is_empty());
    drop(history);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn forget_only_suppresses_the_current_playback_session() {
    let dir = tempfile::tempdir().unwrap();
    let dirs = plico_platform::app_dirs::AppDirectories::isolated(dir.path(), dir.path());
    let open = || History::from_store(Preferences::new(&dirs));
    let current = dir.path().join("one/movie.mp4");
    let other = dir.path().join("two/movie.mp4");
    let length = Duration::from_secs(120);
    let at = Duration::from_secs(15);
    let mut history = open();
    history.remember(&other, at, length, false);
    history.remember(&current, at, length, false);
    history.forget(&other, Some(&current));
    history.remember(&current, at * 2, length, false);
    assert_eq!(history.entries(), &[(current.clone(), 30000, 120000)]);
    history.remember(&other, at, length, false);
    history.forget(&current, Some(&current));
    history.remember(&current, at * 3, length, false);
    drop(history);
    let mut history = open();
    assert_eq!(history.entries(), &[(other, 15000, 120000)]);
    assert_eq!(history.begin(&current), Duration::ZERO);
    history.remember(&current, at, length, false);
    assert_eq!(history.entries()[0].0, current);
}

#[test]
fn old_records_upgrade_and_track_paths_follow_history_privacy() {
    let root = tempfile::tempdir().unwrap();
    let dirs = plico_platform::app_dirs::AppDirectories::isolated(root.path(), root.path());
    let store = || Preferences::new(&dirs);
    let file = root.path().join("old.mkv");
    let sub = root.path().join("translation.srt");
    store()
        .set(KEY, &(true, [(file.clone(), 5678_u64, 12345_u64)]))
        .unwrap();
    let open = || History::from_store(store());
    let mut history = open();
    assert_eq!(history.begin(&file), Duration::from_millis(5678));
    let choices = Choices {
        subtitles: vec![Attachment::primary(sub.clone())],
        ..Default::default()
    };
    history.set_choices(&file, choices.clone());
    drop(history);
    let mut history = open();
    assert_eq!(history.choices(&file).unwrap().subtitles[0].file, sub);
    history.forget(&file, Some(&file));
    history.set_choices(&file, choices.clone());
    drop(history);
    let mut history = open();
    assert!(history.choices.is_empty());
    let length = Duration::from_secs(100);
    history.remember(&file, Duration::ZERO, length, false);
    history.set_choices(&file, choices.clone());
    for i in 0..LIMIT {
        history.remember(
            &root.path().join(format!("{i}.mp4")),
            Duration::ZERO,
            length,
            false,
        );
    }
    assert!(history.choices.is_empty());
    history.remember(&file, Duration::ZERO, length, false);
    history.set_choices(&file, choices);
    history.clear();
    drop(history);
    assert!(open().choices.is_empty());
}

#[test]
fn projected_skips_match_a_full_pass_including_history_eviction() {
    let mut history = History::default();
    history.toggle();
    let root = std::env::temp_dir();
    let files: Vec<_> = (0..LIMIT * 2)
        .map(|i| root.join(format!("{i}.mkv")))
        .collect();
    let length = Duration::from_secs(120);
    for (i, path) in files.iter().take(LIMIT).enumerate() {
        history.remember(path, Duration::from_secs(10 + i as u64), length, false);
    }
    let current = &files[LIMIT];
    let order = [0, LIMIT - 1, LIMIT - 1, LIMIT + 1, 1, 4, 2, 3, LIMIT - 2];
    let projected = history.upcoming_skip(
        current,
        &mut order.iter().map(|&i| (files[i].as_path(), length)),
    );
    history.remember(current, length, length, true);
    let mut actual = Duration::ZERO;
    for i in order {
        actual += history.begin(&files[i]);
        history.remember(&files[i], length, length, true);
    }
    assert!(!actual.is_zero());
    assert_eq!(projected, actual);
}
