//! Optional ASS fonts belong to a local movie, never to a download's temp path.
use std::{borrow::Cow, ffi::CStr, fs, io::Read, path::Path};

const COUNT: usize = 128;
const BYTES: usize = 32 << 20;

pub(super) fn for_track<'a>(
    embedded: impl Iterator<Item = &'a [u8]>,
    movie: Option<&CStr>,
) -> impl Iterator<Item = Cow<'a, [u8]>> {
    let mut remaining = BYTES;
    let attachments: Vec<_> = embedded
        .filter_map(|bytes| {
            remaining = remaining.checked_sub(bytes.len())?;
            Some(Cow::Borrowed(bytes))
        })
        .take(COUNT)
        .collect();
    let slots = COUNT - attachments.len();
    let mut paths = Vec::new();
    if slots > 0
        && remaining > 0
        && let Some(parent) = movie.and_then(super::local_path).and_then(Path::parent)
    {
        for name in ["Fonts", "fonts", "FONTS"] {
            let dir = parent.join(name);
            if !dir.symlink_metadata().is_ok_and(|m| m.is_dir()) {
                continue;
            }
            let Ok(entries) = dir.read_dir() else {
                continue;
            };
            for entry in entries.take(1024).flatten() {
                let path = entry.path();
                if path.extension().is_some_and(|ext| {
                    ["ttf", "otf", "ttc", "otc"]
                        .iter()
                        .any(|s| ext.eq_ignore_ascii_case(s))
                }) && entry.file_type().is_ok_and(|t| t.is_file())
                {
                    paths.push(path);
                }
            }
            paths.sort_unstable();
            break;
        }
    }
    // libass copies the bytes. Read one font at a time rather than buffering
    // the entire folder in addition to the library's private copy.
    attachments.into_iter().chain(
        paths
            .into_iter()
            .filter_map(move |path| {
                let mut open = fs::File::options();
                open.read(true);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    open.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
                }
                let file = open.open(path).ok()?;
                let meta = file.metadata().ok()?;
                if !meta.is_file() || meta.len() < 12 || meta.len() > remaining as u64 {
                    return None;
                }
                // Charge even malformed or truncated files against the I/O budget.
                remaining -= meta.len() as usize;
                let mut bytes = Vec::new();
                file.take(meta.len()).read_to_end(&mut bytes).ok()?;
                if bytes.len() as u64 != meta.len()
                    || !matches!(&bytes[..4], b"\0\x01\0\0" | b"OTTO" | b"ttcf" | b"true")
                {
                    return None;
                }
                Some(Cow::Owned(bytes))
            })
            .take(slots),
    )
}

#[test]
fn local_fonts_respect_attachment_limits_and_ignore_links() {
    let root = tempfile::tempdir().unwrap();
    let movie =
        std::ffi::CString::new(root.path().join("movie.mkv").as_os_str().as_encoded_bytes())
            .unwrap();
    let dir = root.path().join("fonts");
    fs::create_dir(&dir).unwrap();
    let bytes = b"OTTOabcdefgh";
    fs::write(dir.join("fixture.OTF"), bytes).unwrap();
    fs::write(dir.join("ignored.txt"), bytes).unwrap();
    fs::write(dir.join("bad.ttf"), b"invalid data").unwrap();
    fs::File::create(dir.join("big.ttc"))
        .unwrap()
        .set_len(BYTES as u64 + 1)
        .unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(dir.join("fixture.OTF"), dir.join("link.otf")).unwrap();
    assert_eq!(for_track(std::iter::empty(), None).count(), 0);
    assert_eq!(
        for_track(std::iter::empty(), Some(&movie)).collect::<Vec<_>>(),
        vec![bytes.as_slice()]
    );
    let full = for_track(
        std::iter::repeat_n(bytes.as_slice(), COUNT + 1),
        Some(&movie),
    )
    .collect::<Vec<_>>();
    assert_eq!(full.len(), COUNT);
    assert!(full.iter().all(|b| matches!(b, Cow::Borrowed(_))));
}

#[test]
#[cfg(target_os = "linux")]
#[ignore = "tools/test-ass.sh disables system fonts for this process"]
fn isolated_movie_fonts() {
    use crate::ffmpeg::{Captions, Source};
    use std::time::Duration;
    let root = std::path::PathBuf::from(std::env::var_os("PLICO_TEST_ASS").unwrap());
    let path = |file: &str| {
        std::ffi::CString::new(root.join(file).as_os_str().as_encoded_bytes()).unwrap()
    };
    let movie = path("local/styled.mp4");
    let tracks = crate::ffmpeg::Input::open(&path("styled.mp4"))
        .unwrap()
        .tracks();
    assert!(!tracks.has_font_attachments);
    for (file, index) in [("styled.ass", -1), ("embedded.mkv", 1)] {
        for local in [false, true, false] {
            let mut reader = Captions::open(
                Source::local(&path(file)),
                index,
                None,
                Duration::ZERO,
                if local {
                    tracks.movie_fonts(Source::local(&movie))
                } else {
                    None
                },
            )
            .unwrap();
            let at = Duration::from_secs(2);
            while reader.needs_data(at) {
                reader.at(at).unwrap();
            }
            let layer = reader
                .styled
                .as_mut()
                .unwrap()
                .render(at, [640, 360], Default::default())
                .unwrap();
            assert_eq!(!layer.runs.is_empty(), local, "{file}");
        }
    }
}
