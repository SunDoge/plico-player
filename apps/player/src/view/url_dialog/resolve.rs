//! Only an explicit request in Open URL starts the optional external resolver.
use std::{
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc::{self, Receiver, Sender},
    thread::JoinHandle,
    time::{Duration, Instant},
};

const FAILURE: &str = "No playable stream found. Try a direct media link.";
const LIMIT: u64 = 64 * 1024;
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Streams {
    pub height: Option<u32>,
    pub title: Option<String>,
    pub video: PathBuf,
    pub audio: Option<PathBuf>,
}

type Result = std::result::Result<Streams, &'static str>;

pub(super) enum State {
    Pending {
        _cancel: Sender<()>,
        result: Receiver<Result>,
    },
    Done(Result),
}

impl State {
    pub(super) fn poll(&mut self) -> bool {
        let Self::Pending { result, .. } = self else {
            return false;
        };
        *self = Self::Done(match result.try_recv() {
            Ok(outcome) => outcome,
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(_) => Err(FAILURE),
        });
        true
    }
}

pub(super) fn start(
    page: PathBuf,
    max_height: Option<u16>,
    wake: Option<plico_desktop::WakeCallback>,
) -> (State, Option<JoinHandle<()>>) {
    let (cancel, rx) = mpsc::channel();
    let (tx, result) = mpsc::channel();
    let thread = std::thread::Builder::new()
        .name("player-webpage".into())
        .spawn(move || {
            let outcome = extract(&page, max_height, rx);
            if tx.send(outcome).is_ok()
                && let Some(wake) = wake
            {
                wake();
            }
        });
    match thread {
        Ok(worker) => (
            State::Pending {
                _cancel: cancel,
                result,
            },
            Some(worker),
        ),
        Err(_) => (State::Done(Err("Cannot start the web resolver.")), None),
    }
}

// Each template emits a JSON string or null. Explicit fields avoid
// mistaking multiple playlist entries for a video/audio pair.
fn streams(raw: &str) -> Result {
    let mut lines = raw.lines();
    let mut next = || -> std::result::Result<Option<PathBuf>, &'static str> {
        let url: Option<String> =
            serde_json::from_str(lines.next().ok_or(FAILURE)?).map_err(|_| FAILURE)?;
        url.map(|s| crate::media::parse(&s).map_err(|_| FAILURE))
            .transpose()
    };
    let video = next()?.ok_or(FAILURE)?;
    let audio = next()?;
    let title: Option<String> =
        serde_json::from_str(lines.next().ok_or(FAILURE)?).map_err(|_| FAILURE)?;
    // Keep signed URLs and control characters out of window/system titles.
    let title = title.map(|s| s.trim().to_owned()).filter(|s| {
        !s.is_empty() && s.len() <= 1024 && !s.contains("://") && !s.chars().any(char::is_control)
    });
    let height = serde_json::from_str(lines.next().ok_or(FAILURE)?).map_err(|_| FAILURE)?;
    if lines.next().is_some() || audio.as_ref() == Some(&video) {
        return Err(FAILURE);
    }
    Ok(Streams {
        height,
        video,
        audio,
        title,
    })
}

fn extract(page: &Path, max_height: Option<u16>, cancel: Receiver<()>) -> Result {
    // Apply the ceiling to both split and combined renditions. Falling back
    // to audio alone here would silently discard the picture.
    let ceiling = max_height
        .map(|h| format!("[height<={h}]"))
        .unwrap_or_default();
    let audio_only = if max_height.is_none() {
        "/bestaudio"
    } else {
        ""
    };
    let format = if page.to_str().and_then(super::danmaku::page_id).is_some() {
        // Different renditions can use different CDNs. Prefer ordinary HTTPS
        // mirrors to mcdn peers on nonstandard ports for each reader separately.
        let video = format!("bestvideo{ceiling}");
        format!(
            "({video}[url!*=.mcdn.]/{video})+(bestaudio[url!*=.mcdn.]/bestaudio)/best{ceiling}{audio_only}"
        )
    } else {
        format!("bestvideo{ceiling}+bestaudio/best{ceiling}{audio_only}")
    };
    // Anonymous files keep signed links out of argv and avoid pipe
    // backpressure while we monitor the child for cancellation.
    let mut input = tempfile::tempfile().map_err(|_| FAILURE)?;
    let mut output = tempfile::tempfile().map_err(|_| FAILURE)?;
    writeln!(input, "{}", page.to_str().ok_or(FAILURE)?).map_err(|_| FAILURE)?;
    input.rewind().map_err(|_| FAILURE)?;
    let mut child = Command::new("yt-dlp")
        .args([
            "--ignore-config",
            "--no-plugin-dirs",
            "--no-cache-dir",
            "--no-remote-components",
            "--no-js-runtimes",
            "--no-playlist",
            "--playlist-end",
            "1",
            "--socket-timeout",
            "8",
            "--retries",
            "1",
            "--format",
            &format,
            "--output-na-placeholder",
            "null",
            "--print",
            "%(requested_formats.0.url,url)j",
            "--print",
            "%(requested_formats.1.url)j",
            "--print",
            "%(title)j",
            "--print",
            "%(requested_formats.0.height,height)j",
            "--batch-file",
            "-",
        ])
        .stdin(input)
        .stdout(output.try_clone().map_err(|_| FAILURE)?)
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => "Install yt-dlp on PATH to open web pages.",
            _ => "Cannot start yt-dlp.",
        })?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) => return Err(FAILURE),
            Ok(None) if start.elapsed() < Duration::from_secs(30) => {
                if matches!(
                    cancel.recv_timeout(Duration::from_millis(40)),
                    Err(mpsc::RecvTimeoutError::Timeout)
                ) {
                    continue;
                }
            }
            _ => {}
        }
        let _ = child.kill();
        let _ = child.wait();
        return Err("Web page lookup stopped or timed out.");
    }
    let mut raw = String::new();
    output.rewind().map_err(|_| FAILURE)?;
    output
        .take(LIMIT + 1)
        .read_to_string(&mut raw)
        .map_err(|_| FAILURE)?;
    if raw.len() as u64 > LIMIT {
        return Err(FAILURE);
    }
    streams(&raw)
}

#[test]
fn validates_both_streams_and_rejects_extra_entries() {
    for audio in [
        "file:///tmp/local",
        "https://user:pass@host/",
        "https://cdn.test/video",
    ] {
        assert_eq!(
            streams(&format!(
                "\"https://cdn.test/video\"\n\"{audio}\"\nnull\nnull"
            )),
            Err(FAILURE)
        );
    }
    let direct = "\"https://cdn.test/video\"\nnull\n";
    assert_eq!(streams(&format!("{direct}null\nnull\nnull")), Err(FAILURE));
    assert_eq!(
        streams(&format!(
            "{direct}\"https://cdn.test/video?token=hidden\"\nnull"
        ))
        .unwrap()
        .title,
        None
    );
    let pair =
        streams("\"https://cdn.test/video\"\n\"https://audio.test/track\"\n\"Clip\"\n720").unwrap();
    assert_eq!(pair.audio.unwrap(), Path::new("https://audio.test/track"));
    assert_eq!(pair.height, Some(720));
    assert_eq!(pair.title.as_deref(), Some("Clip"));
}
