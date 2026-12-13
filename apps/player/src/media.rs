//! A queue entry is either a native path or a canonical HTTP(S) URI. Never
//! apply path normalization to a URI (it would collapse the double slash).
use std::path::{Path, PathBuf};

// Validate the whole selection before replacing playback. Never echo arbitrary
// clipboard text into an error or interpret relative paths against our cwd.
pub(crate) fn clipboard(text: &str) -> Result<Vec<PathBuf>, &'static str> {
    let invalid = "Copy a media URL or an absolute path to an existing file";
    let mut files = Vec::new();
    for line in text.lines().map(str::trim).filter(|s| !s.is_empty()) {
        if files.len() == 128 {
            return Err("Open at most 128 clipboard entries at once");
        }
        if line.chars().any(char::is_control) {
            return Err(invalid);
        }
        let path = if Path::new(line).is_absolute() {
            PathBuf::from(line)
        } else if line
            .get(..5)
            .is_some_and(|s| s.eq_ignore_ascii_case("file:"))
        {
            let url = url::Url::parse(line).map_err(|_| invalid)?;
            if url.host().is_some() || url.query().is_some() || url.fragment().is_some() {
                return Err(invalid);
            }
            url.to_file_path().map_err(|_| invalid)?
        } else {
            files.push(parse(line).map_err(|_| invalid)?);
            continue;
        };
        if !path.is_file() {
            return Err(invalid);
        }
        files.push(path);
    }
    if files.is_empty() {
        return Err(invalid);
    }
    Ok(files)
}

#[test]
fn clipboard_validates_whole_selection_before_opening() {
    let path = std::env::current_exe().unwrap();
    let uri = url::Url::from_file_path(&path).unwrap();
    let input = format!(
        "{uri}\r\n\n https://EXAMPLE.org/media#start\n{}",
        path.display()
    );
    assert_eq!(
        clipboard(&input).unwrap(),
        [path.clone(), "https://example.org/media".into(), path]
    );
    for bad in [
        "",
        "file://other/path",
        "relative.mp4",
        "https://secret@host/test",
        "https://example.org/media\nnot a path",
    ] {
        assert!(clipboard(bad).is_err());
    }
    assert!(clipboard(&"https://example.org/file\n".repeat(129)).is_err());
}

pub(crate) fn is_url(path: &Path) -> bool {
    let bytes = path.as_os_str().as_encoded_bytes();
    bytes.starts_with(b"http://") || bytes.starts_with(b"https://")
}

pub(crate) fn parse(input: &str) -> Result<PathBuf, &'static str> {
    let raw = input.trim();
    let invalid = "Enter an HTTP or HTTPS media URL";
    if raw.chars().any(char::is_control) {
        return Err(invalid);
    }
    let mut url = url::Url::parse(raw).map_err(|_| invalid)?;
    if !matches!(url.scheme(), "http" | "https") || !url.has_host() || !raw.contains("://") {
        return Err(invalid);
    }
    if url.password().is_some() || !url.username().is_empty() {
        return Err("URLs containing login credentials are not supported");
    }
    url.set_fragment(None);
    Ok(PathBuf::from(url.as_str()))
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) fn system_title(path: &Path, title: Option<&str>) -> String {
    title
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| {
            display(path)
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        })
}

pub(crate) fn display(path: &Path) -> &Path {
    if is_url(path)
        && let Some(raw) = path.to_str()
    {
        return Path::new(raw.split(['?', '#']).next().unwrap_or_default());
    }
    path
}

#[test]
fn handles_remote_urls_without_exposing_signed_queries() {
    let uri = parse(" HTTPS://Example.org/video a.mp4?key=secret#fragment ").unwrap();
    assert_eq!(
        uri.as_os_str(),
        "https://example.org/video%20a.mp4?key=secret"
    );
    assert_eq!(
        display(&uri).as_os_str(),
        "https://example.org/video%20a.mp4"
    );
    for bad in [
        "file:///tmp/video",
        "https://me:secret@example.org",
        "http://",
        "ftp://host",
        "http://host/\na",
    ] {
        assert!(parse(bad).is_err());
    }
    assert!(!is_url(Path::new("/tmp/https://example.org")));
}
