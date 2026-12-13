//! Read local lists without opening streams or recursively expanding playlists.
mod pls;
use super::{Attachment, Batch, Lane, tracks::QueueLanguages};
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
pub(in crate::view) fn media_extensions() -> Vec<String> {
    VIDEO
        .iter()
        .chain(crate::ffmpeg::AUDIO_EXTENSIONS)
        .copied()
        .map(String::from)
        .collect()
}

pub(in crate::view) fn is_video(path: &Path) -> bool {
    extension(path, VIDEO)
}

pub(super) fn is_xml(path: &Path) -> bool {
    !crate::media::is_url(path) && extension(path, &["xml"])
}

pub(super) fn media(path: &Path) -> bool {
    is_video(path) || extension(path, crate::ffmpeg::AUDIO_EXTENSIONS)
}

fn extension(path: &Path, allowed: &[&str]) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| allowed.iter().any(|name| name.eq_ignore_ascii_case(ext)))
}

fn playlist(path: &Path) -> bool {
    extension(path, &["m3u", "m3u8", "pls"])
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

const LANGUAGES: &str = "#PLICO-LANGUAGES:";

// Other M3U readers can ignore this comment. It belongs only to the next entry.
const ANGLE: &str = "#PLICO-ANGLE:";
const PICTURE: &str = "#PLICO-PICTURE:";
const CAPTIONS: &str = "#PLICO-CAPTIONS:";
const SOUNDTRACKS: &str = "#PLICO-AUDIO:";
const DANMAKU: &str = "#PLICO-DANMAKU:";
const SUBTITLE: &str = "#PLICO-SUBTITLE:";
const SECONDARY: &str = "#PLICO-SECONDARY-SUBTITLE:";
const MAX_TRACKS: usize = 64;

fn resolve_entry(base: &Path, line: &str, number: usize) -> Result<PathBuf, String> {
    if line.starts_with("//") || line.starts_with(r"\") {
        return Err(format!(
            "Network paths are not supported on line {}",
            number
        ));
    }
    let file = match line.split_once("://") {
        Some((scheme, _)) if scheme.eq_ignore_ascii_case("file") => url::Url::parse(line)
            .ok()
            .filter(|uri| uri.host_str().is_none())
            .and_then(|uri| uri.to_file_path().ok())
            .filter(|path| !path.as_os_str().as_encoded_bytes().starts_with(b"//"))
            .ok_or_else(|| format!("Expected a local file on line {}", number))?,
        Some(_) => {
            crate::media::parse(line).map_err(|reason| format!("Line {}: {reason}", number))?
        }
        None => base.join(line),
    };
    if !crate::media::is_url(&file) && (!media(&file) || !file.is_file()) {
        return Err(format!(
            "Missing or unsupported media on line {}: {}",
            number,
            file.display()
        ));
    }
    Ok(file)
}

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
    let contents = contents.trim_start_matches('\u{feff}');
    if extension(path, &["pls"]) {
        return pls::read(contents, base, batch);
    }
    let start = batch.files.len();
    let mut languages = None;
    let mut tracks = Vec::new();
    let mut count = 0;
    let mut audio = None;
    let mut danmaku = None;
    let mut angle = None;
    let mut picture = None;
    let mut captions = None;
    for (i, line) in contents.lines().enumerate() {
        let line = line.trim();
        if line.starts_with("#EXT-X-") {
            return Err("Open HLS streams with their HTTP or HTTPS URL".into());
        }
        if let Some(raw) = line.strip_prefix(LANGUAGES) {
            let choice: QueueLanguages = serde_json::from_str(raw)
                .map_err(|_| format!("Invalid playlist languages on line {}", i + 1))?;
            if !choice.valid() || languages.is_some() || batch.files.len() != start {
                return Err(format!(
                    "Invalid or misplaced playlist languages on line {}",
                    i + 1
                ));
            }
            languages = Some(choice);
            continue;
        }
        if let Some(name) = line.strip_prefix(DANMAKU) {
            if danmaku.is_some() || !safe_local_name(name) || !is_xml(Path::new(name)) {
                return Err(format!("Invalid local danmaku on line {}", i + 1));
            }
            danmaku = Some(std::path::absolute(base.join(name)).map_err(|e| e.to_string())?);
            continue;
        }
        if let Some(raw) = line.strip_prefix(ANGLE) {
            let choice: crate::playback::VideoChoice = serde_json::from_str(raw)
                .map_err(|_| format!("Invalid video angle on line {}", i + 1))?;
            if angle.is_some() || !choice.valid() {
                return Err(format!(
                    "Invalid or duplicate video angle on line {}",
                    i + 1
                ));
            }
            angle = Some(choice);
            continue;
        }
        if let Some(raw) = line.strip_prefix(PICTURE) {
            let settings: crate::playback::VideoSettings = serde_json::from_str(raw)
                .map_err(|_| format!("Invalid picture metadata on line {}", i + 1))?;
            if picture.is_some() || !settings.valid() {
                return Err(format!(
                    "Invalid or duplicate picture settings on line {}",
                    i + 1
                ));
            }
            picture = Some(settings);
            continue;
        }
        if let Some(raw) = line.strip_prefix(CAPTIONS) {
            let mut setup: super::CaptionSetup = serde_json::from_str(raw)
                .map_err(|_| format!("Invalid caption metadata on line {}", i + 1))?;
            if captions.is_some() || !setup.valid() {
                return Err(format!(
                    "Invalid or duplicate caption selection on line {}",
                    i + 1
                ));
            }
            for path in setup.paths() {
                if !safe_local_name(path.to_str().unwrap_or_default()) {
                    return Err(format!("Invalid local caption on line {}", i + 1));
                }
                *path = std::path::absolute(base.join(&*path)).map_err(|e| e.to_string())?;
            }
            captions = Some(setup);
            continue;
        }
        if let Some(raw) = line.strip_prefix(SOUNDTRACKS) {
            if audio.is_some() {
                return Err(format!("Duplicate audio metadata on line {}", i + 1));
            }
            let mut saved: super::Soundtracks = serde_json::from_str(raw)
                .map_err(|_| format!("Invalid audio metadata on line {}", i + 1))?;
            if !saved.valid() {
                return Err(format!("Invalid audio selection on line {}", i + 1));
            }
            for file in &mut saved.files {
                if !media(file) || !safe_local_name(file.to_str().unwrap_or_default()) {
                    return Err(format!("Invalid local audio on line {}", i + 1));
                }
                *file = std::path::absolute(base.join(&*file)).map_err(|e| e.to_string())?;
            }
            let total = saved.files.len();
            saved.remove_missing();
            batch.missing += total - saved.files.len();
            audio = Some(saved);
            continue;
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
                || !safe_local_name(name)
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
        let file = resolve_entry(base, line, i + 1)?;
        if let Some(xml) = danmaku.take() {
            if crate::media::is_url(&file) || !is_video(&file) {
                return Err("Danmaku requires a local video".into());
            }
            if xml.is_file() {
                batch.danmaku.insert(batch.files.len(), xml);
            } else {
                batch.missing += 1;
            }
        }
        if let Some(choice) = angle.take() {
            if crate::media::is_url(&file) {
                return Err("Video angles require local media".into());
            }
            batch.angles.insert(batch.files.len(), choice);
        }
        if let Some(settings) = picture.take() {
            if crate::media::is_url(&file) {
                return Err("Picture settings require local media".into());
            }
            if settings != Default::default() {
                batch.pictures.insert(batch.files.len(), settings);
            }
        }
        if let Some(setup) = captions.take() {
            if crate::media::is_url(&file) {
                return Err("Caption selections require local video or music".into());
            }
            batch.captions.insert(batch.files.len(), setup);
        }
        if let Some(saved) = audio.take()
            && saved.valid()
        {
            if crate::media::is_url(&file) {
                return Err("Audio selections require local media".into());
            }
            batch.audio.insert(batch.files.len(), saved);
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
    if danmaku.is_some() {
        return Err("Danmaku without a following video".into());
    }
    if audio.is_some() {
        return Err("Audio without a following media entry".into());
    }
    if angle.is_some() {
        return Err("Video angle without a following media entry".into());
    }
    if picture.is_some() {
        return Err("Picture settings without a following media entry".into());
    }
    if captions.is_some() {
        return Err("Caption selection without a following media entry".into());
    }
    if count != 0 {
        return Err("Subtitle without a following media entry".into());
    }
    batch.languages = languages.unwrap_or_default();
    if batch.files.len() == start {
        return Err("The playlist is empty".into());
    }
    Ok(())
}

// When both halves are dropped, the .idx demuxer opens its .sub itself.
// Do not treat the binary payload as another movie in the queue.
pub(super) fn without_vobsub_data(mut paths: Vec<PathBuf>) -> Vec<PathBuf> {
    if paths.iter().any(|p| extension(p, &["sub"])) {
        let payloads = paths
            .iter()
            .filter(|p| !crate::media::is_url(p) && extension(p, &["idx"]))
            .map(|p| p.with_extension("sub"))
            .collect::<std::collections::HashSet<_>>();
        paths.retain(|p| !payloads.contains(p));
    }
    paths
}

pub(super) fn expand(paths: Vec<PathBuf>) -> Result<Batch, String> {
    let mut result = Batch::default();
    let paths = without_vobsub_data(paths);
    let mixed = paths.len() > 1;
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
    // A list-wide choice must never leak into unrelated inputs opened together.
    if mixed {
        result.languages = QueueLanguages::default();
    }
    Ok(result)
}

fn safe_local_name(name: &str) -> bool {
    !name.is_empty()
        && !name.contains(['\n', '\r', '\0'])
        && name.trim() == name
        && !name.contains("://")
        && !name.starts_with("//")
        && !name.starts_with('\\')
}

fn local_name<'a>(file: &'a Path, dir: &Path) -> Result<&'a str, String> {
    let relative = file.strip_prefix(dir).unwrap_or(file);
    let name = relative.to_str().ok_or("Playlist requires UTF-8 paths")?;
    if !safe_local_name(name) {
        return Err("Cannot export this local path as a playlist entry".into());
    }
    Ok(name)
}

pub(super) fn save(path: &Path, batch: &Batch) -> Result<(), String> {
    let files = &batch.files;
    if !extension(path, &["m3u", "m3u8"]) {
        return Err("Choose a .m3u or .m3u8 file name".into());
    }
    if files.is_empty() || files.len() > MAX_ENTRIES {
        return Err("Invalid playlist length".into());
    }
    let path = std::path::absolute(path).map_err(|e| e.to_string())?;
    let dir = path.parent().ok_or("Invalid playlist path")?;
    let mut contents = String::from("#EXTM3U\n");
    if batch.languages != QueueLanguages::default() {
        contents.push_str(LANGUAGES);
        contents.push_str(&serde_json::to_string(&batch.languages).map_err(|e| e.to_string())?);
        contents.push('\n');
    }
    for (index, file) in files.iter().enumerate() {
        if let Some(xml) = batch.danmaku.get(&index) {
            if crate::media::is_url(file) || !is_video(file) || !is_xml(xml) {
                return Err("Invalid danmaku attachment".into());
            }
            contents.push_str(DANMAKU);
            contents.push_str(local_name(xml, dir)?);
            contents.push('\n');
        }
        if let Some(choice) = batch.angles.get(&index) {
            if !choice.valid() || crate::media::is_url(file) {
                return Err("Invalid video angle".into());
            }
            contents.push_str(ANGLE);
            contents.push_str(&serde_json::to_string(choice).map_err(|e| e.to_string())?);
            contents.push('\n');
        }
        if let Some(settings) = batch.pictures.get(&index) {
            if !settings.valid() || crate::media::is_url(file) {
                return Err("Invalid picture settings".into());
            }
            contents.push_str(PICTURE);
            contents.push_str(&serde_json::to_string(settings).map_err(|e| e.to_string())?);
            contents.push('\n');
        }
        if let Some(setup) = batch.captions.get(&index) {
            if !setup.valid() || crate::media::is_url(file) {
                return Err("Invalid caption selection".into());
            }
            let mut portable = setup.clone();
            for path in portable.paths() {
                *path = PathBuf::from(local_name(path, dir)?);
            }
            contents.push_str(CAPTIONS);
            contents.push_str(&serde_json::to_string(&portable).map_err(|e| e.to_string())?);
            contents.push('\n');
        }
        if let Some(saved) = batch.audio.get(&index) {
            if !saved.valid() || crate::media::is_url(file) {
                return Err("Invalid audio selection".into());
            }
            let mut portable = saved.clone();
            for file in &mut portable.files {
                if !file.is_absolute() || !media(file) || !file.is_file() {
                    return Err("Missing or unsupported local audio".into());
                }
                *file = PathBuf::from(local_name(file, dir)?);
            }
            contents.push_str(SOUNDTRACKS);
            contents.push_str(&serde_json::to_string(&portable).map_err(|e| e.to_string())?);
            contents.push('\n');
        }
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
    fn vobsub_pair_is_one_attachment_in_either_order() {
        let movie = PathBuf::from("movie.mkv");
        let idx = PathBuf::from("movie.en.idx");
        let sub = idx.with_extension("sub");
        for paths in [
            vec![movie.clone(), idx.clone(), sub.clone()],
            vec![sub, idx.clone(), movie.clone()],
        ] {
            for batch in [Batch::from(paths.clone()), expand(paths).unwrap()] {
                assert_eq!(batch.files, std::slice::from_ref(&movie));
                assert_eq!(batch.loose, std::slice::from_ref(&idx));
            }
        }
    }

    #[test]
    fn playlist_languages_only_apply_to_one_whole_list() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("language.m3u8");
        let movie = dir.path().join("clip.mp4");
        fs::write(&movie, []).unwrap();
        let tag = r#"#PLICO-LANGUAGES:{"audio":null,"primary":{"Prefer":"Traditional"},"secondary":"Off"}"#;
        for bad in [
            format!("{tag}\n{tag}\nclip.mp4"),
            format!("clip.mp4\n{tag}\nclip.mp4"),
            format!("{}\nclip.mp4", tag.replace("Traditional", "Imaginary")),
            format!("{LANGUAGES}{{}}\nclip.mp4"),
        ] {
            fs::write(&file, &bad).unwrap();
            assert!(expand(vec![file.clone()]).is_err(), "{bad}");
        }
        fs::write(&file, format!("#EXTM3U\n{tag}\nclip.mp4")).unwrap();
        let batch = expand(vec![file.clone()]).unwrap();
        let effective = batch.languages.apply(crate::language::Languages {
            audio: crate::language::Language::Japanese,
            subtitles: None,
            secondary: Some(crate::language::Language::English),
        });
        assert_eq!(effective.audio, crate::language::Language::Japanese);
        assert_eq!(
            effective.subtitles,
            Some(crate::language::Language::Traditional)
        );
        assert_eq!(effective.secondary, None);
        for paths in [
            vec![movie.clone(), file.clone()],
            vec![file.clone(), movie.clone()],
            vec![file.clone(), file.clone()],
        ] {
            assert_eq!(expand(paths).unwrap().languages, QueueLanguages::default());
        }
        let mut view = super::super::PlayerView::default();
        view.list.replace(vec![movie]);
        view.install_files(batch, true);
        assert_eq!(view.list.files.len(), 2);
        assert_eq!(view.list.languages, QueueLanguages::default());
    }

    #[test]
    fn angles_require_one_local_entry_and_valid_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("angles.m3u8");
        fs::write(dir.path().join("clip.mp4"), []).unwrap();
        let tag = r#"#PLICO-ANGLE:{"index":1,"label":"Stage"}"#;
        for bad in [
            tag.to_string(),
            format!("{tag}\n{tag}\nclip.mp4"),
            format!("{tag}\nhttps://example.org/clip.mp4"),
            format!("{}\nclip.mp4", tag.replace(":1", ":-1")),
            format!("{}\nclip.mp4", tag.replace("Stage", "")),
        ] {
            fs::write(&file, &bad).unwrap();
            assert!(expand(vec![file.clone()]).is_err(), "{bad}");
        }
    }

    #[test]
    fn picture_metadata_rejects_unsafe_values_and_ambiguous_entries() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("picture.m3u8");
        std::fs::write(dir.path().join("clip.mp4"), []).unwrap();
        let settings = crate::playback::VideoSettings {
            turns: 1,
            ..Default::default()
        };
        let tag = format!("{PICTURE}{}", serde_json::to_string(&settings).unwrap());
        for bad in [
            format!("{tag}\n{tag}\nclip.mp4"),
            format!("{tag}\nhttps://example.org/clip.mp4"),
            format!("clip.mp4\n{tag}"),
            format!("{PICTURE}{{}}\nclip.mp4"),
            format!(
                "{}\nclip.mp4",
                tag.replace("\"percent\":100", "\"percent\":0")
            ),
            format!("{}\nclip.mp4", tag.replace("\"turns\":1", "\"turns\":4")),
        ] {
            std::fs::write(&file, &bad).unwrap();
            assert!(expand(vec![file.clone()]).is_err(), "{bad}");
        }
        std::fs::write(
            &file,
            format!("{tag}\n#EXTINF:10,First\nclip.mp4\nclip.mp4"),
        )
        .unwrap();
        let parsed = expand(vec![dir.path().join("clip.mp4"), file]).unwrap();
        assert_eq!(parsed.pictures, [(1, settings)].into());
    }

    #[test]
    fn caption_metadata_checks_timing_encoding_and_paths() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("tracks.m3u8");
        std::fs::write(dir.path().join("movie.mp4"), []).unwrap();
        let line = r#"#PLICO-CAPTIONS:[{"source":{"Sidecar":"zh.srt"},"timing":{"delay_ms":200,"scale":1000000000},"charset":"GBK"},null]"#;
        for bad in [
            line.replace("1000000000", "0"),
            line.replace("200", "60001"),
            line.replace("GBK", "unknown charset"),
            line.replace("zh.srt", "https://example.org/zh.srt"),
            format!("{line}\n{line}"),
        ] {
            std::fs::write(&file, format!("{bad}\nmovie.mp4")).unwrap();
            assert!(expand(vec![file.clone()]).is_err(), "{bad}");
        }
        std::fs::write(&file, format!("{line}\nmovie.mp4")).unwrap();
        let parsed = expand(vec![file.clone()]).unwrap();
        // Metadata is an identity hint, never a request to open a sidecar.
        assert!(parsed.subtitles.is_empty());
        assert_eq!(
            parsed.captions[&0].0[0].as_ref().unwrap().charset(),
            Some(encoding_rs::GBK)
        );
        let exported = dir.path().join("saved.m3u8");
        save(&exported, &parsed).unwrap();
        assert!(std::fs::read_to_string(&exported).unwrap().contains(line));
        assert_eq!(expand(vec![exported]).unwrap().captions, parsed.captions);
    }

    #[test]
    fn audio_metadata_requires_one_valid_local_selection_per_entry() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tracks.m3u8");
        std::fs::write(dir.path().join("movie.mp4"), []).unwrap();
        let line = r#"#PLICO-AUDIO:{"files":["dub.flac"],"selected":{"External":{"file":0,"stream":1}},"delay_ms":50}"#;
        for body in [
            line.to_string(),
            format!("{line}\n{line}\nmovie.mp4"),
            format!("{line}\nmovie.mp4").replace("dub.flac", "https://example.org/dub.flac"),
            format!("{line}\nmovie.mp4").replace("dub.flac", "note.txt"),
            format!("{line}\nmovie.mp4").replace("\"file\":0", "\"file\":1"),
            format!("{line}\nmovie.mp4").replace(":50", ":50000"),
        ] {
            std::fs::write(&path, &body).unwrap();
            assert!(expand(vec![path.clone()]).is_err(), "{body}");
        }
        std::fs::write(&path, format!("{line}\nmovie.mp4")).unwrap();
        let batch = expand(vec![path]).unwrap();
        assert_eq!(batch.missing, 1);
        assert!(batch.audio.is_empty());
    }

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
