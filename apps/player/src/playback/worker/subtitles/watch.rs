//! Watch parent directories so atomically replacing a subtitle keeps working.
use super::*;
use notify::{Event, EventKind, RecursiveMode, Watcher};
use std::{path::Path, sync::Weak};

type Sender = Weak<mpsc::Sender<Command>>;

pub(super) struct Watch {
    _watcher: notify::RecommendedWatcher,
    token: Arc<()>,
    pub(super) deadline: Option<Instant>,
}

impl Reader {
    pub(super) fn enable_watch(&mut self, tracks: &Tracks, sender: &Sender) -> Option<String> {
        let track = tracks.subtitles.get(self.state.track?)?;
        if track.download.is_some() {
            return None;
        }
        let file = track.external.as_ref()?;
        self.watch = Watch::start(file, sender.clone());
        self.watch.is_none().then(|| {
            "Cannot watch this subtitle folder. Use Reload subtitles after editing.".into()
        })
    }
}

impl Watch {
    fn start(file: &std::ffi::CStr, tx: Sender) -> Option<Self> {
        #[cfg(unix)]
        let path = Path::new(
            <std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(file.to_bytes()),
        );
        #[cfg(not(unix))]
        let path = Path::new(file.to_str().ok()?);
        let dir = std::fs::canonicalize(
            path.parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new(".")),
        )
        .ok()?;
        let target = dir.join(path.file_name()?);
        let payload = target
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("idx"))
            .then(|| target.with_extension("sub"));
        let token = Arc::new(());
        let key = token.clone();
        let mut watcher = notify::recommended_watcher(move |event: notify::Result<Event>| {
            let Ok(event) = event else { return };
            if matches!(event.kind, EventKind::Create(_) | EventKind::Modify(_))
                && (event.paths.contains(&target)
                    || payload
                        .as_ref()
                        .is_some_and(|file| event.paths.contains(file)))
                && let Some(tx) = tx.upgrade()
            {
                let _ = tx.send(Command::SubtitleEdited(key.clone()));
            }
        })
        .ok()?;
        watcher.watch(&dir, RecursiveMode::NonRecursive).ok()?;
        Some(Self {
            _watcher: watcher,
            token,
            deadline: None,
        })
    }
}

impl Session<'_> {
    pub(in crate::playback::worker) fn watch_subtitles(&mut self, sender: Option<Sender>) {
        self.subtitle_events = sender;
        let mut failure = None;
        for reader in &mut self.captions {
            reader.watch = None;
            if let Some(sender) = &self.subtitle_events
                && let Some(error) = reader.enable_watch(&self.tracks, sender)
            {
                failure = Some(error);
            }
        }
        if let Some(error) = failure {
            self.report(error);
        }
    }

    pub(in crate::playback::worker) fn subtitle_edited(&mut self, token: Arc<()>) {
        for watch in self.captions.iter_mut().filter_map(|r| r.watch.as_mut()) {
            if Arc::ptr_eq(&watch.token, &token) {
                watch.deadline = Some(Instant::now() + Duration::from_millis(250));
            }
        }
    }

    pub(in crate::playback::worker) fn refresh_edited_subtitles(&mut self) -> Option<Instant> {
        self.subtitle_events.as_ref()?;
        let mut next = None;
        for lane in [Lane::Primary, Lane::Secondary] {
            let reader = &mut self.captions[lane as usize];
            let Some(watch) = &mut reader.watch else {
                continue;
            };
            let Some(at) = watch.deadline else { continue };
            if at > Instant::now() {
                next = Some(next.map_or(at, |prev: Instant| prev.min(at)));
            } else {
                watch.deadline = None;
                let revision = reader.state.revision;
                self.reload_subtitle(lane, revision);
            }
        }
        next
    }
}
