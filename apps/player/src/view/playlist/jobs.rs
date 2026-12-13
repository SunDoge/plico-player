use super::{files, relink::Relink, *};
use std::{sync::mpsc, thread::JoinHandle};

pub(in crate::view) enum Job {
    Restore(plico_platform::preferences::Preferences),
    Clipboard(String),
    Locate(PathBuf, Relink),
    Import(Vec<PathBuf>, bool),
    Export(PathBuf, Box<Batch>),
}

enum Done {
    Restored(Option<Box<Playlist>>),
    Direct(Vec<PathBuf>),
    Imported(Batch, bool),
    Saved,
    Located(PathBuf, Relink),
}

pub(in crate::view) struct Task {
    rx: mpsc::Receiver<Result<Done, String>>,
    session: Option<u64>,
    thread: JoinHandle<()>,
}

// Probe on the playlist worker before changing any queue entry. Do not
// interpret a replacement path as a link, folder or nested playlist.
fn probe_replacement(path: PathBuf) -> Result<PathBuf, String> {
    if !path.is_absolute() || crate::media::is_url(&path) || !files::media(&path) || !path.is_file()
    {
        return Err("Choose a local video or audio file".into());
    }
    let file = std::ffi::CString::new(path.as_os_str().as_encoded_bytes())
        .map_err(|_| "Invalid media path")?;
    let input = crate::ffmpeg::Input::from_source(crate::ffmpeg::Source::local(&file))?;
    let tracks = input.tracks();
    if !tracks.has_video && tracks.audio.is_empty() {
        return Err("No audio or video found in the selected file".into());
    }
    Ok(path)
}

impl PlayerView {
    pub(in crate::view) fn locate_file(&mut self, path: PathBuf) {
        if let Some(old) = self.path.as_deref() {
            let attachments = Relink::snapshot(&mut self.list, old);
            self.queue_job(Job::Locate(path, attachments));
        }
    }

    fn relink_current(&mut self, path: PathBuf, attachments: Relink) {
        let Some(old) = self.path.as_deref() else {
            return;
        };
        if crate::media::is_url(old) || !self.list.current_matches(old) {
            return;
        }
        let Some(restore) = self.playback.as_ref().and_then(Playback::retry_point) else {
            return;
        };
        let i = self.list.current;
        self.series_scan = None;
        self.list.durations.stop();
        self.list.durations.values.remove(&i);
        attachments.apply(&mut self.list);
        self.bookmarks.copy_to(&path);
        self.list.files[i] = path.clone();
        // Rediscover sidecars at the new path. Explicit attachments and
        // per-item settings are already keyed by this playlist occurrence.
        self.open(path, Some(restore.transport));
    }

    pub(in crate::view) fn accept_files(&mut self, mut files: Vec<PathBuf>, append: bool) {
        for file in &mut files {
            if let Some(raw) = file.to_str()
                && raw.split_once("://").is_some_and(|(scheme, _)| {
                    scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")
                })
            {
                match crate::media::parse(raw) {
                    Ok(url) => *file = url,
                    Err(error) => {
                        self.load_error = Some(error.into());
                        return;
                    }
                }
            }
        }
        if files.is_empty() {
            return;
        }
        if self.queue_task.is_some() || self.list_review.is_some() {
            self.load_error = Some("A playlist operation is still running".into());
            return;
        }
        self.load_error = None;
        if files.iter().any(|path| files::needs_expansion(path)) {
            self.queue_job(Job::Import(files, append));
        } else {
            self.install_direct(files, append);
        }
    }

    fn install_direct(&mut self, files: Vec<PathBuf>, append: bool) {
        let single = files.len() == 1
            && !append
            && !files::is_xml(&files[0])
            && crate::ffmpeg::subtitle_format(&files[0]).is_none();
        self.install_files(files.into(), append);
        if single {
            self.discover_series();
        }
    }

    pub(in crate::view) fn queue_job(&mut self, job: Job) {
        if self.queue_task.is_some() {
            return;
        }
        let wake = self.wake.clone();
        let (tx, rx) = mpsc::channel();
        let session = matches!(job, Job::Locate(..)).then_some(self.input_epoch);
        let worker = std::thread::Builder::new()
            .name("player-playlist".into())
            .spawn(move || {
                let result = match job {
                    Job::Locate(path, attachments) => probe_replacement(path).map(|path| {
                        let moved = attachments.resolve(&path);
                        Done::Located(path, moved)
                    }),
                    Job::Restore(store) => restore::load(&store).map(Done::Restored),
                    Job::Clipboard(text) => crate::media::clipboard(&text)
                        .map_err(String::from)
                        .and_then(|paths| {
                            if paths.iter().any(|path| {
                                crate::media::is_url(path) || files::needs_expansion(path)
                            }) {
                                files::expand(paths).map(|items| Done::Imported(items, false))
                            } else {
                                Ok(Done::Direct(paths))
                            }
                        }),
                    Job::Import(paths, append) => {
                        files::expand(paths).map(|items| Done::Imported(items, append))
                    }
                    Job::Export(path, paths) => files::save(&path, &paths).map(|_| Done::Saved),
                };
                let _ = tx.send(result);
                if let Some(wake) = wake {
                    wake();
                }
            });
        match worker {
            Ok(thread) => {
                self.queue_task = Some(Task {
                    thread,
                    rx,
                    session,
                });
                self.load_error = None;
            }
            Err(e) => self.load_error = Some(e.to_string()),
        }
    }

    pub(in crate::view) fn poll_playlist(&mut self) {
        let Some(task) = &self.queue_task else { return };
        let result = match task.rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => Err("Playlist operation failed".into()),
            Ok(result) => result,
        };
        let stale = task
            .session
            .is_some_and(|session| session != self.input_epoch);
        self.finish_playlist();
        self.refresh = true;
        if stale {
            return;
        }
        match result {
            Ok(Done::Restored(list)) => {
                if let Some(list) = list
                    && self.path.is_none()
                    && self.list.files.is_empty()
                    && self.can_restore_playlist()
                {
                    self.list = *list;
                    self.open_session(
                        self.list.files[self.list.current].clone(),
                        None,
                        false,
                        None,
                    );
                }
            }
            Ok(Done::Direct(files)) => self.install_direct(files, false),
            Ok(Done::Imported(files, append)) => {
                self.review_list(files, review::Operation::Import { append })
            }
            Ok(Done::Located(path, moved)) => self.relink_current(path, moved),
            Ok(Done::Saved) => {}
            Err(error) => self.load_error = Some(error),
        }
    }

    pub(in crate::view) fn finish_playlist(&mut self) {
        if let Some(task) = self.queue_task.take() {
            let _ = task.thread.join();
        }
    }
}

#[test]
fn dialogs_append_export_and_failed_import_keep_the_selection() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("intro.mp4");
    std::fs::write(&file, []).unwrap();
    let mut view = PlayerView::with_files(vec![file.clone(), file.clone()]);
    view.list.current = 1;
    let dialog = |view: &mut PlayerView, picker, path: &std::path::Path| {
        view.choose_file(picker);
        let request = view.take_effect().unwrap();
        assert!(matches!(
            (picker, &request.payload),
            (Picker::AppendFolder, EffectPayload::DialogPickDirectory(_))
                | (Picker::SaveList, EffectPayload::DialogSave(_))
                | (Picker::Open, EffectPayload::DialogOpen(_))
        ));
        view.complete_effect(EffectCompletion {
            id: request.id,
            op: request.payload.op(),
            result: EffectResult::DialogPaths(Some(vec![path.to_str().unwrap().to_owned()])),
        });
        await_job(view);
    };
    dialog(&mut view, Picker::AppendFolder, root.path());
    assert_eq!(view.list.files.len(), 3);
    let saved = root.path().join("saved.m3u8");
    dialog(&mut view, Picker::SaveList, &saved);
    let expected = vec![file; 3];
    assert_eq!(files::expand(vec![saved.clone()]).unwrap().files, expected);
    std::fs::write(&saved, "intro.mp4\nmissing.mp4").unwrap();
    dialog(&mut view, Picker::Open, &saved);
    assert!(
        view.load_error
            .as_deref()
            .unwrap_or_default()
            .contains("line 2")
    );
    assert_eq!(view.list.files, expected);
    assert_eq!(view.list.current, 1);
}

#[test]
#[ignore = "run tools/test-music.sh with a private audio sink and Vulkan"]
fn playlist_switches_keep_audio() {
    let dir = PathBuf::from(std::env::var_os("PLICO_TEST_MUSIC").unwrap());
    let path = dir.join("switch.m3u8");
    files::save(
        &path,
        &vec![dir.join("sync.mkv"), dir.join("sync.mkv")].into(),
    )
    .unwrap();
    let mut view = PlayerView::with_files(vec![path]);
    view.set_gpu_context(None);
    for i in 0..10 {
        if i != 0 {
            view.select(i % 2);
        }
        let start = std::time::Instant::now();
        loop {
            view.poll_updates();
            assert!(view.load_error.is_none(), "{:?}", view.load_error);
            assert!(
                start.elapsed() < Duration::from_secs(6),
                "switch {i} stalled"
            );
            if let Some(playback) = &view.playback {
                let snapshot = playback.snapshot();
                assert!(snapshot.error.is_none(), "switch {i}: {:?}", snapshot.error);
                if snapshot.frame.is_some() && snapshot.position >= Duration::from_millis(320) {
                    assert!(snapshot.audio.is_some(), "no audio on switch {i}");
                    assert_eq!(view.list.current, i % 2);
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

#[cfg(test)]
pub(super) fn await_job(view: &mut PlayerView) {
    let start = std::time::Instant::now();
    while view.queue_task.is_some() {
        view.poll_updates();
        assert!(start.elapsed() < Duration::from_secs(3));
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn clipboard_preserves_queue_until_online_entries_are_approved() {
    let old = PathBuf::from("current.mp4");
    let mut view = PlayerView::default();
    view.list.append(vec![old.clone()]);
    for (text, review) in [
        ("https://example.org/video?token=private", true),
        ("https://example.org/one\nhttps://example.org/two", true),
        ("https://example.org/one\ninvalid", false),
    ] {
        view.choose_file(Picker::Clipboard);
        let request = view.take_effect().unwrap();
        assert!(matches!(request.payload, EffectPayload::ClipboardRead));
        view.complete_effect(EffectCompletion {
            id: request.id,
            op: request.payload.op(),
            result: EffectResult::ClipboardText(Some(text.into())),
        });
        await_job(&mut view);
        assert_eq!(view.list_review.is_some(), review);
        assert_eq!(view.load_error.is_some(), !review);
        if review {
            view.resolve_list(false);
        }
        assert_eq!(view.list.files, std::slice::from_ref(&old));
        assert!(view.playback.is_none());
    }
}
