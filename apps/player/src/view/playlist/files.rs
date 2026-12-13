//! Read local lists without opening streams or recursively expanding playlists.
use super::{Attachment, Batch, Lane};
use std::{
    cmp::Ordering,
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
};

const MAX_BYTES: u64 = 8 * 1024 * 1024;
pub(super) const MAX_ENTRIES: usize = 50_000;
const VIDEO: &[&str] = &[
    "3gp", "asf", "avi", "flv", "m2ts", "m4v", "mkv", "mov", "mp4", "mpeg", "mpg", "mts", "ogv",
    "ts", "vob", "webm", "wmv",
];
pub(super) fn is_video(path: &Path) -> bool {
    extension(path, VIDEO)
}

fn media(path: &Path) -> bool {
    is_video(path) || extension(path, crate::ffmpeg::AUDIO_EXTENSIONS)
}

fn extension(path: &Path, allowed: &[&str]) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| allowed.iter().any(|name| name.eq_ignore_ascii_case(ext)))
}

fn playlist(path: &Path) -> bool {
    extension(path, &["m3u", "m3u8"])
}

pub(super) fn needs_expansion(path: &Path) -> bool {
    !crate::media::is_url(path) && (playlist(path) || path.is_dir())
}

// Compare digit runs as strings to avoid overflow on large IDs.
pub(super) fn natural(mut a: &[u8], mut b: &[u8]) -> Ordering {
    while let (Some(&x), Some(&y)) = (a.first(), b.first()) {
        let order = if x.is_ascii_digit() && y.is_ascii_digit() {
            let digits = |s: &[u8]| s.iter().take_while(|v| v.is_ascii_digit()).count();
            let (left, rest) = a.split_at(digits(a));
            a = rest;
            let (right, rest) = b.split_at(digits(b));
            b = rest;
            let trim = |s: &[u8]| s.iter().take_while(|v| **v == b'0').count();
            let l = &left[trim(left)..];
            let r = &right[trim(right)..];
            l.len()
                .cmp(&r.len())
                .then_with(|| l.cmp(r))
                .then_with(|| left.len().cmp(&right.len()))
        } else {
            a = &a[1..];
            b = &b[1..];
            x.to_ascii_lowercase().cmp(&y.to_ascii_lowercase())
        };
        if order != Ordering::Equal {
            return order;
        }
    }
    a.len().cmp(&b.len())
}

fn folder(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut files = Vec::new();
    for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
        let file = entry.map_err(|e| e.to_string())?.path();
        if media(&file) && file.is_file() {
            files.push(file);
            if files.len() > MAX_ENTRIES {
                return Err("Too many files in folder".into());
            }
        }
    }
    files.sort_unstable_by(|a, b| {
        natural(
            a.as_os_str().as_encoded_bytes(),
            b.as_os_str().as_encoded_bytes(),
        )
        .then_with(|| a.cmp(b))
    });
    if files.is_empty() {
        return Err("No media files in this folder".into());
    }
    Ok(files)
}

// Other M3U readers can ignore this comment. It belongs only to the next entry.
const SUBTITLE: &str = "#PLICO-SUBTITLE:";
const SECONDARY: &str = "#PLICO-SECONDARY-SUBTITLE:";
const MAX_TRACKS: usize = 64;

fn read_list(path: &Path, batch: &mut Batch) -> Result<(), String> {
    if !path.is_file() {
        return Err("Playlist must be a regular file".into());
    }
    let mut contents = String::new();
    File::open(path)
        .and_then(|f| f.take(MAX_BYTES + 1).read_to_string(&mut contents))
        .map_err(|e| e.to_string())?;
    if contents.len() as u64 > MAX_BYTES {
        return Err("Playlist exceeds 8 MiB".into());
    }
    let base = path.parent().unwrap_or(Path::new("."));
    let start = batch.files.len();
    let mut tracks = Vec::new();
    let mut count = 0;
    for (i, line) in contents.trim_start_matches('\u{feff}').lines().enumerate() {
        let line = line.trim();
        if line.starts_with("#EXT-X-") {
            return Err("Open HLS streams with their HTTP or HTTPS URL".into());
        }
        if let Some((lane, name)) = line
            .strip_prefix(SUBTITLE)
            .map(|name| (Lane::Primary, name))
            .or_else(|| {
                line.strip_prefix(SECONDARY)
                    .map(|name| (Lane::Secondary, name))
            })
        {
            count += 1;
            if count > MAX_TRACKS
                || name.contains("://")
                || name.starts_with("//")
                || name.starts_with('\\')
                || name.contains('\0')
                || name.trim() != name
                || crate::ffmpeg::subtitle_format(Path::new(name)).is_none()
            {
                return Err(format!("Invalid local subtitle on line {}", i + 1));
            }
            let file = std::path::absolute(base.join(name)).map_err(|e| e.to_string())?;
            if file.is_file() {
                tracks.push(Attachment { lane, file });
            } else {
                batch.missing += 1;
            }
            continue;
        }
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with("//") || line.starts_with(r"\") {
            return Err(format!("Network paths are not supported on line {}", i + 1));
        }
        let file = match line.split_once("://") {
            Some((scheme, _)) if scheme.eq_ignore_ascii_case("file") => url::Url::parse(line)
                .ok()
                .filter(|uri| uri.host_str().is_none())
                .and_then(|uri| uri.to_file_path().ok())
                .filter(|path| !path.as_os_str().as_encoded_bytes().starts_with(b"//"))
                .ok_or_else(|| format!("Expected a local file on line {}", i + 1))?,
            Some(_) => {
                crate::media::parse(line).map_err(|reason| format!("Line {}: {reason}", i + 1))?
            }
            None => base.join(line),
        };
        if !crate::media::is_url(&file) && (!media(&file) || !file.is_file()) {
            return Err(format!(
                "Missing or unsupported media on line {}: {}",
                i + 1,
                file.display()
            ));
        }
        if !tracks.is_empty() {
            batch
                .subtitles
                .insert(batch.files.len(), std::mem::take(&mut tracks));
        }
        count = 0;
        batch.files.push(file);
        if batch.files.len() > MAX_ENTRIES {
            return Err("Too many playlist entries".into());
        }
    }
    if count != 0 {
        return Err("Subtitle without a following media entry".into());
    }
    if batch.files.len() == start {
        return Err("The playlist is empty".into());
    }
    Ok(())
}

pub(super) fn expand(paths: Vec<PathBuf>) -> Result<Batch, String> {
    let mut result = Batch::default();
    for path in paths {
        if crate::media::is_url(&path) {
            result.push(path);
        } else if path.is_dir() {
            result.files.extend(folder(&path)?);
        } else if playlist(&path) {
            read_list(&path, &mut result)?;
        } else {
            result.push(path);
        }
        if result.files.len() + result.loose.len() > MAX_ENTRIES {
            return Err("Too many playlist entries".into());
        }
    }
    Ok(result)
}

fn local_name<'a>(file: &'a Path, dir: &Path) -> Result<&'a str, String> {
    let relative = file.strip_prefix(dir).unwrap_or(file);
    let name = relative.to_str().ok_or("Playlist requires UTF-8 paths")?;
    if name.contains(['\n', '\r'])
        || name.trim() != name
        || name.contains("://")
        || name.starts_with("//")
        || name.starts_with('\\')
    {
        return Err("Cannot export this local path as a playlist entry".into());
    }
    Ok(name)
}

pub(super) fn save(path: &Path, batch: &Batch) -> Result<(), String> {
    let files = &batch.files;
    if !playlist(path) {
        return Err("Choose a .m3u or .m3u8 file name".into());
    }
    if files.is_empty() || files.len() > MAX_ENTRIES {
        return Err("Invalid playlist length".into());
    }
    let path = std::path::absolute(path).map_err(|e| e.to_string())?;
    let dir = path.parent().ok_or("Invalid playlist path")?;
    let mut contents = String::from("#EXTM3U\n");
    for (index, file) in files.iter().enumerate() {
        if let Some(tracks) = batch.subtitles.get(&index) {
            if tracks.len() > MAX_TRACKS {
                return Err("Too many subtitles for one playlist entry".into());
            }
            for Attachment { lane, file: track } in tracks {
                if crate::media::is_url(track) || crate::ffmpeg::subtitle_format(track).is_none() {
                    return Err("Only local subtitle files can be exported".into());
                }
                let track = std::path::absolute(track).map_err(|e| e.to_string())?;
                contents.push_str(match lane {
                    Lane::Primary => SUBTITLE,
                    Lane::Secondary => SECONDARY,
                });
                contents.push_str(local_name(&track, dir)?);
                contents.push('\n');
            }
        }
        if crate::media::is_url(file) {
            let url = crate::media::parse(file.to_str().ok_or("Invalid media URL")?)?;
            contents.push_str(url.to_str().ok_or("Invalid media URL")?);
        } else {
            let file = std::path::absolute(file).map_err(|e| e.to_string())?;
            if !media(&file) || !file.is_file() {
                return Err(format!("Missing or unsupported media: {}", file.display()));
            }
            let name = local_name(&file, dir)?;
            if name.starts_with('#') {
                contents.push_str("./");
            }
            contents.push_str(name);
        }
        contents.push('\n');
        if contents.len() as u64 > MAX_BYTES {
            return Err("Playlist exceeds 8 MiB".into());
        }
    }
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
    tmp.write_all(contents.as_bytes())
        .map_err(|e| e.to_string())?;
    tmp.persist(path).map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_order_and_portable_m3u_roundtrip() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("动画");
        fs::create_dir(&dir).unwrap();
        let names = [
            "#预告.MP4",
            "Episode 2.mkv",
            "Episode 02.mkv",
            "episode 10.mkv",
            "Episode 99999999999999999999999.mkv",
        ];
        for name in names
            .into_iter()
            .chain(["Episode 2.srt", "cover.png", "queue.m3u"])
        {
            fs::write(dir.join(name), []).unwrap();
        }
        fs::create_dir(dir.join("folder.mp4")).unwrap();
        let files = folder(&dir).unwrap();
        assert_eq!(files, names.map(|name| dir.join(name)));
        let path = dir.join("queue.m3u8");
        let list = vec![files[3].clone(), files[0].clone(), files[3].clone()];
        save(&path, &list.clone().into()).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "#EXTM3U\nepisode 10.mkv\n./#预告.MP4\nepisode 10.mkv\n"
        );
        let moved = root.path().join("moved");
        fs::rename(&dir, &moved).unwrap();
        assert_eq!(
            expand(vec![moved.join("queue.m3u8")]).unwrap().files,
            list.iter()
                .map(|p| moved.join(p.file_name().unwrap()))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn extended_utf8_list_and_invalid_entries() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let path = dir.join("list.M3U");
        let file = dir.join("中文 1.flac");
        fs::write(&file, []).unwrap();
        let uri = url::Url::from_file_path(&file).unwrap();
        fs::write(
            &path,
            format!("\u{feff}#EXTM3U\r\n#EXTINF:2,Sample\r\n{uri}\r\n中文 1.flac\r\n"),
        )
        .unwrap();
        assert_eq!(
            expand(vec![path.clone()]).unwrap().files,
            [file.clone(), file.clone()]
        );
        for invalid in [
            "#EXT-X-VERSION:3",
            "https://user:password@example.test/a.mp4",
            "ftp://example.test/a.mp4",
            "file://server/share/a.mp4",
            "file:////server/share/a.mp4",
            "missing.mkv",
            "list.M3U",
            "//server/share/file.mkv",
        ] {
            fs::write(&path, format!("中文 1.flac\n{invalid}")).unwrap();
            assert!(expand(vec![path.clone()]).is_err());
        }
        fs::write(&path, "previous").unwrap();
        assert!(save(&path, &vec![file.clone(), dir.join("missing.mp4")].into()).is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), "previous");
        assert!(save(&file, &vec![file.clone()].into()).is_err());
    }
}
