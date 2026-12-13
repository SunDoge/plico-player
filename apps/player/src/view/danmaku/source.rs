use super::timeline::{Filter, Track};
use std::{
    io::{Read, Seek},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

const LIMIT: u64 = 12 * 1024 * 1024;
const FAILED: &str = "Cannot download Bilibili comments. Check the video ID and connection.";
type Result<T> = std::result::Result<T, &'static str>;

pub(super) enum Source {
    Local(PathBuf),
    Sidecar(PathBuf),
    Page(String),
    Filter(Arc<Track>, Filter),
}

pub(super) fn parse_page(input: &str) -> Result<(String, u32)> {
    let input = input.trim();
    let invalid = "Enter a BV number or a bilibili.com/video link.";
    let mut page = 1;
    let id = if input.starts_with("BV") {
        input.to_owned()
    } else {
        let url = url::Url::parse(input).map_err(|_| invalid)?;
        if !matches!(url.scheme(), "http" | "https")
            || !matches!(
                url.host_str(),
                Some("www.bilibili.com" | "bilibili.com" | "m.bilibili.com")
            )
        {
            return Err(invalid);
        }
        if let Some((_, p)) = url.query_pairs().find(|(key, _)| key == "p") {
            page = p
                .parse()
                .ok()
                .filter(|p| *p > 0)
                .ok_or("Invalid page number.")?;
        }
        url.path()
            .strip_prefix("/video/")
            .ok_or(invalid)?
            .trim_end_matches('/')
            .to_owned()
    };
    if id.len() != 12 || !id.starts_with("BV") || !id.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err(invalid);
    }
    Ok((id, page))
}

fn read(input: impl Read) -> Result<String> {
    let mut data = String::new();
    input
        .take(LIMIT + 1)
        .read_to_string(&mut data)
        .map_err(|_| "Expected UTF-8 Bilibili XML.")?;
    if data.len() as u64 > LIMIT {
        return Err("Danmaku file exceeds 12 MiB.");
    }
    Ok(data)
}

fn get(url: &str, cancel: &AtomicBool) -> Result<String> {
    if cancel.load(Ordering::Relaxed) {
        return Err(FAILED);
    }
    let mut output = tempfile::tempfile().map_err(|_| FAILED)?;
    // Bilibili serves raw deflate as Content-Encoding: deflate. Keep TLS
    // verification enabled and never follow redirects to an arbitrary host.
    let mut child = Command::new("curl")
        .args([
            "-q",
            "--silent",
            "--fail",
            "--compressed",
            "--proto",
            "=https",
            "--max-time",
            "15",
            "--max-filesize",
            &LIMIT.to_string(),
            "--referer",
            "https://www.bilibili.com/",
            url,
        ])
        .stdin(Stdio::null())
        .stdout(output.try_clone().map_err(|_| FAILED)?)
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "Online comments require curl on PATH.")?;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) => return Err(FAILED),
            Ok(None) if !cancel.load(Ordering::Relaxed) => {
                std::thread::sleep(Duration::from_millis(35))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(FAILED);
            }
        }
    }
    output.rewind().map_err(|_| FAILED)?;
    read(output)
}

#[derive(serde::Deserialize)]
struct Page {
    cid: u64,
    page: u32,
}

fn resolve(input: &str, mut fetch: impl FnMut(&str) -> Result<String>) -> Result<String> {
    let (bv, page) = parse_page(input)?;
    #[derive(serde::Deserialize)]
    struct Response {
        code: i32,
        data: Option<Vec<Page>>,
    }
    let body = fetch(&format!(
        "https://api.bilibili.com/x/player/pagelist?bvid={bv}"
    ))?;
    let response: Response = serde_json::from_str(&body).map_err(|_| FAILED)?;
    if response.code != 0 {
        return Err(FAILED);
    }
    let part = response
        .data
        .ok_or(FAILED)?
        .into_iter()
        .find(|p| p.page == page && p.cid != 0)
        .ok_or("No such video part.")?;
    fetch(&format!("https://comment.bilibili.com/{}.xml", part.cid))
}

fn local(path: &Path) -> Result<String> {
    if !path.is_file() {
        return Err("Choose a local XML file.");
    }
    read(std::fs::File::open(path).map_err(|_| "Cannot open the XML file.")?)
}

// Only inspect exact sibling names. Skip symlinks and unrelated XML silently.
fn sidecar(video: &Path) -> Option<Track> {
    ["danmaku.xml", "xml", "XML"].into_iter().find_map(|ext| {
        let path = video.with_extension(ext);
        if !path.symlink_metadata().ok()?.is_file() {
            return None;
        }
        let xml = local(&path).ok()?;
        Track::parse(&xml).ok()
    })
}

pub(super) struct Job {
    pub filtering: bool,
    pub local: Option<PathBuf>,
    cancel: Arc<AtomicBool>,
    pub rx: mpsc::Receiver<Result<Option<Arc<Track>>>>,
}

impl Job {
    pub fn start(source: Source, wake: Option<plico_desktop::WakeCallback>) -> Result<Self> {
        let local_path = match &source {
            Source::Local(path) => Some(path.clone()),
            _ => None,
        };
        let filtering = matches!(source, Source::Filter(..));
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("player-danmaku".into())
            .spawn(move || {
                let result = match source {
                    Source::Sidecar(path) => Ok(sidecar(&path)),
                    Source::Local(path) => {
                        local(&path).and_then(|xml| Track::parse(&xml)).map(Some)
                    }
                    Source::Page(input) => resolve(&input, |url| get(url, &flag))
                        .and_then(|xml| Track::parse(&xml))
                        .map(Some),
                    Source::Filter(track, filter) => Ok(Some(track.filtered(filter))),
                }
                .map(|track| track.map(Arc::new));
                if tx.send(result).is_ok()
                    && let Some(wake) = wake
                {
                    wake();
                }
            })
            .map_err(|_| "Could not start the danmaku loader.")?;
        Ok(Self {
            filtering,
            local: local_path,
            cancel,
            rx,
        })
    }
}
impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selects_part_and_never_fetches_input_urls() {
        let mut urls = Vec::new();
        let xml = resolve(
            "https://www.bilibili.com/video/BV1xx411c7mD/?p=2&foo=bar",
            |url| {
                urls.push(url.to_owned());
                Ok(if urls.len() == 1 {
                    r#"{"code":0,"data":[{"page":1,"cid":11},{"page":2,"cid":12}]}"#
                } else {
                    "<i/>"
                }
                .into())
            },
        )
        .unwrap();
        assert_eq!(xml, "<i/>");
        assert_eq!(
            urls,
            [
                "https://api.bilibili.com/x/player/pagelist?bvid=BV1xx411c7mD",
                "https://comment.bilibili.com/12.xml"
            ]
        );
        for bad in [
            "https://bilibili.com.test/video/BV1xx411c7mD",
            "https://bilibili.com/video/BV1xx411c7mD?p=0",
            "BV1xx411c7mD&foo=1",
        ] {
            assert!(resolve(bad, |_| panic!("unexpected request")).is_err());
        }
    }
    #[test]
    #[ignore = "requires curl and access to Bilibili"]
    fn live_bilibili_danmaku() {
        let xml = resolve("BV1xx411c7mD", |url| get(url, &AtomicBool::new(false))).unwrap();
        assert!(Track::parse(&xml).unwrap().len() > 0);
    }
}
