use crate::preferences::Writer;
use plico_platform::preferences::Preferences;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

const KEY: &str = "recent-v1";
const LIMIT: usize = 50;

// Absolute file name, resume point and last known duration, in milliseconds.
type Entry = (PathBuf, u64, u64);
type Records = (bool, Vec<Entry>);

#[derive(Default)]
pub(crate) struct History {
    entries: Vec<Entry>,
    enabled: bool,
    writer: Option<Writer<Records>>,
    suppressed: bool,
}

impl History {
    pub(crate) fn from_store(store: Preferences) -> Self {
        let (enabled, mut entries): Records = store.get(KEY).unwrap_or((true, Vec::new()));
        entries.truncate(LIMIT);
        if !enabled {
            entries.clear();
        }
        Self {
            enabled,
            entries,
            writer: Writer::new(store, KEY, Duration::ZERO),
            suppressed: false,
        }
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn begin(&mut self, path: &Path) -> Duration {
        self.suppressed = false;
        self.entries
            .iter()
            .find(|e| e.0 == path)
            .map_or(Duration::ZERO, |e| Duration::from_millis(e.1))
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
        self.entries.retain(|e| e.0 != path);
        self.entries
            .insert(0, (path.to_owned(), resume, duration.as_millis() as u64));
        self.entries.truncate(LIMIT);
        self.persist();
    }

    pub fn forget(&mut self, path: &Path, playing: Option<&Path>) {
        let Some(index) = self.entries.iter().position(|entry| entry.0 == path) else {
            return;
        };
        self.entries.remove(index);
        // Only a new playback session may put this file back into Recent.
        self.suppressed |= playing == Some(path);
        self.persist();
    }

    pub fn clear(&mut self) {
        self.entries.clear();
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
            writer.save((self.enabled, self.entries.clone()));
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
