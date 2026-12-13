use super::*;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver},
};

type Result = std::result::Result<tempfile::TempPath, &'static str>;

pub(super) struct Download {
    cancel: Arc<AtomicBool>,
    receiver: Receiver<Result>,
}

impl Drop for Download {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl PlayerView {
    pub(in crate::view) fn fetch_subtitle(&mut self, url: PathBuf) {
        let Some(dialog) = self.url.as_mut() else {
            return;
        };
        if dialog.lane.is_none() || dialog.download.is_some() {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let wake = self.wake.clone();
        let (sender, receiver) = mpsc::channel();
        dialog.error = None;
        match std::thread::Builder::new()
            .name("player-subtitle".into())
            .spawn(move || {
                let result = crate::ffmpeg::download_subtitle(&url, &flag);
                if sender.send(result).is_ok()
                    && let Some(wake) = wake
                {
                    wake();
                }
            }) {
            Ok(worker) => {
                self.stopping.retain(|w| !w.is_finished());
                self.stopping.push(worker);
                dialog.download = Some(Download { cancel, receiver });
            }
            Err(_) => dialog.error = Some("Could not start the subtitle download."),
        }
    }

    pub(super) fn poll_subtitle(&mut self) {
        let Some(dialog) = &mut self.url else { return };
        let (Some(lane), Some(download)) = (dialog.lane, &dialog.download) else {
            return;
        };
        match download.receiver.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return,
            Ok(Ok(file)) => {
                if let Some(playback) = &self.playback {
                    playback.online_subtitle(lane, file);
                }
                self.url = None;
            }
            result => {
                dialog.download = None;
                dialog.error = Some(match result {
                    Ok(Err(error)) => error,
                    _ => "Subtitle download interrupted.",
                });
            }
        }
        self.refresh = true;
    }
}

impl Dialog {
    pub(in crate::view) fn subtitles(lane: Lane) -> Self {
        Self {
            lane: Some(lane),
            ..Default::default()
        }
    }

    pub(in crate::view) fn is_subtitle(&self) -> bool {
        self.lane.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ffmpeg::{download_subtitle, serve_once};
    use std::time::Instant;

    #[test]
    fn validates_remote_tracks_and_discards_private_paths() {
        for (name, body) in [
            (
                "track.vtt?signature=hidden",
                "WEBVTT\n\n00:00:00.000 --> 00:00:03.000\nFirst\n",
            ),
            ("lyrics.lrc", "[00:00.00]First\n[00:02.00]Second\n"),
        ] {
            let (url, server) = serve_once(name, body.as_bytes().to_vec());
            let file = download_subtitle(
                std::path::Path::new(url.to_str().unwrap()),
                &AtomicBool::new(false),
            )
            .unwrap();
            server.join().unwrap();
            let path = file.to_path_buf();
            assert!(!path.to_string_lossy().contains("hidden"));
            assert_eq!(std::fs::read_to_string(&path).unwrap(), body);
            drop(file);
            assert!(!path.exists());
        }
        for body in [
            b"#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4,\nfile:///missing.ts\n".to_vec(),
            vec![b' '; 4194305],
        ] {
            let (url, server) = serve_once("invalid.srt?signature=hidden", body);
            let err = download_subtitle(
                std::path::Path::new(url.to_str().unwrap()),
                &AtomicBool::new(false),
            )
            .unwrap_err();
            server.join().unwrap();
            assert!(!err.contains("hidden"));
        }
    }

    #[test]
    fn cancel_stalled_subtitle_dialog() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let mut view = PlayerView::default();
        view.apply(Action::SubtitleUrl(Lane::Secondary));
        let mut app = plico_tree::TreeTester::new(view);
        assert!(app.has_text("Load secondary subtitles from URL"));
        assert!(app.find("Add to playlist").is_none());
        app.type_text(&format!(
            "http://{}/subtitle.srt",
            listener.local_addr().unwrap()
        ));
        app.click("Load");
        let start = Instant::now();
        let _connection = loop {
            if let Ok((stream, _)) = listener.accept() {
                break stream;
            }
            assert!(start.elapsed() < Duration::from_secs(3));
            std::thread::sleep(Duration::from_millis(10));
        };
        app.press_key("Escape");
        assert!(app.view().url.is_none());
        while app.view().stopping.iter().any(|w| !w.is_finished()) {
            assert!(start.elapsed() < Duration::from_secs(4));
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    #[ignore = "run tools/test-video.sh"]
    fn online_subtitle_preserves_other_lane_and_failed_replacement() {
        let path = PathBuf::from(std::env::var_os("PLICO_TEST_VIDEO").unwrap());
        let mut view = PlayerView::default();
        view.open(path.clone(), Some((Duration::ZERO, false)));
        let wait = |v: &mut PlayerView, ready: &dyn Fn(&PlayerView) -> bool| {
            let start = Instant::now();
            loop {
                v.poll_updates();
                if ready(v) {
                    break;
                }
                assert!(
                    start.elapsed() < Duration::from_secs(6),
                    "{:?} {:?}",
                    v.playback.as_ref().unwrap().snapshot().error,
                    v.url.as_ref().and_then(|d| d.error)
                );
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        wait(&mut view, &|v| {
            v.playback.as_ref().unwrap().snapshot().frame.is_some()
        });
        for (lane, text) in [
            (Lane::Primary, "First"),
            (Lane::Secondary, "Second"),
            (Lane::Primary, ""),
        ] {
            let bytes = if text.is_empty() {
                b"<html>not subtitles</html>".to_vec()
            } else {
                format!("1\n00:00:00,000 --> 00:00:05,000\n{text}\n").into_bytes()
            };
            let (url, server) = serve_once("track.srt?token=hidden", bytes);
            view.apply(Action::SubtitleUrl(lane));
            view.apply(Action::FetchSubtitle(url.to_str().unwrap().into()));
            wait(&mut view, &|v| {
                v.url.as_ref().is_none_or(|d| d.error.is_some())
            });
            server.join().unwrap();
            if text.is_empty() {
                assert!(view.url.as_ref().unwrap().error.is_some());
            } else {
                wait(&mut view, &|v| {
                    v.playback
                        .as_ref()
                        .unwrap()
                        .snapshot()
                        .subtitle(lane)
                        .caption
                        .as_deref()
                        == Some(text)
                });
            }
        }
        let state = view.playback.as_ref().unwrap().snapshot();
        assert_eq!(state.primary.caption.as_deref(), Some("First"));
        assert_eq!(state.secondary.caption.as_deref(), Some("Second"));
        assert_eq!(state.position, Duration::ZERO);
        assert_eq!(state.external_subtitle_revision(Lane::Primary), None);
        assert!(view.list.current_subtitles().is_empty());
        let files = state
            .tracks
            .subtitles
            .iter()
            .filter_map(|t| t.external.clone())
            .collect::<Vec<_>>();
        assert_eq!(files.len(), 2);
        // Keep the original bytes through the save dialog and rediscover the
        // resulting sidecar after the online files have been released.
        let index = state.secondary.track.unwrap();
        let original = state.tracks.subtitles[index].download.clone().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let movie = dir.path().join("Episode.01.mp4");
        std::fs::copy(&path, &movie).unwrap();
        let folder = dir.path().join("Subs");
        std::fs::create_dir(&folder).unwrap();
        let saved = folder.join("Episode.01.srt");
        view.apply(Action::SaveOriginal(original));
        let request = std::iter::from_fn(|| view.take_effect())
            .find(|r| matches!(r.payload, EffectPayload::DialogSave(_)))
            .unwrap();
        view.complete_effect(EffectCompletion {
            id: request.id,
            op: request.payload.op(),
            result: EffectResult::DialogPaths(Some(vec![saved.to_string_lossy().into_owned()])),
        });
        drop(state);
        drop(view);
        assert_eq!(
            std::fs::read_to_string(saved).unwrap(),
            "1\n00:00:00,000 --> 00:00:05,000\nSecond\n"
        );
        assert!(
            files
                .iter()
                .all(|path| !std::path::Path::new(path.to_str().unwrap()).exists())
        );
        let mut reopened = PlayerView::default();
        reopened.open(movie, Some((Duration::ZERO, false)));
        wait(&mut reopened, &|v| {
            v.playback
                .as_ref()
                .unwrap()
                .snapshot()
                .primary
                .caption
                .as_deref()
                == Some("Second")
        });
    }
}
