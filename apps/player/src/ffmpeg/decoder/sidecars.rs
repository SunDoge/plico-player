use super::Tracks;
use crate::{ffmpeg::subtitle_format, language::Language};
use std::path::Path;

// Only consider an exact stem or dot-delimited language / accessibility tags.
// In particular "Show.01" must not pick up "Show.010" or "Show.01.E02".
pub(crate) fn suffix<'a>(stem: &str, file: &'a Path) -> Option<&'a str> {
    let rest = file.file_stem()?.to_str()?.strip_prefix(stem)?;
    if rest.is_empty() {
        return Some("");
    }
    let tags = rest.strip_prefix('.')?;
    for tag in tags.split('.') {
        if [
            "forced", "sdh", "cc", "default", "简体", "繁体", "简中", "繁中",
        ]
        .iter()
        .any(|flag| tag.eq_ignore_ascii_case(flag))
        {
            continue;
        }
        let mut parts = tag.split(['-', '_']);
        let lang = parts.next()?;
        if !(2..=3).contains(&lang.len()) || !lang.bytes().all(|b| b.is_ascii_alphabetic()) {
            return None;
        }
        for part in parts {
            if !((matches!(part.len(), 2 | 4) && part.bytes().all(|b| b.is_ascii_alphabetic()))
                || (part.len() == 3 && part.bytes().all(|b| b.is_ascii_digit())))
            {
                return None;
            }
        }
    }
    Some(tags)
}

impl Tracks {
    pub(crate) fn attach_download(&mut self, path: tempfile::TempPath) -> Result<usize, String> {
        let count = self
            .subtitles
            .iter()
            .filter(|t| t.download.is_some())
            .count();
        if count >= 16 {
            return Err("At most 16 online subtitle tracks per session".into());
        }
        let index = self.attach(&path)?;
        let track = &mut self.subtitles[index];
        track.download = Some(std::sync::Arc::new(path));
        track.label = format!("Online subtitles {}", count + 1);
        Ok(index)
    }

    pub(crate) fn attach(&mut self, file: &Path) -> Result<usize, String> {
        // Manual attachments need not share the video's stem. Only infer
        // a trailing language tag, ignoring accessibility suffixes.
        let mut stem = file
            .file_stem()
            .and_then(|v| v.to_str())
            .unwrap_or_default();
        let mut language = None;
        while let Some((base, tag)) = stem.rsplit_once('.') {
            if !["sdh", "forced", "cc", "default"]
                .iter()
                .any(|flag| tag.eq_ignore_ascii_case(flag))
            {
                language = Language::parse(tag);
                break;
            }
            stem = base;
        }
        self.attach_with_language(file, language)
    }

    pub(crate) fn discover(&mut self, path: &Path) {
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let (Some(stem), Ok(entries)) =
            (path.file_stem().and_then(|s| s.to_str()), parent.read_dir())
        else {
            // Preserve direct lookup for non-UTF8 stems and search-only directories.
            for ext in crate::ffmpeg::SUBTITLE_EXTENSIONS {
                let file = path.with_extension(ext);
                if file != path
                    && file.is_file()
                    && (ext != "idx" || crate::ffmpeg::vobsub_pair(&file))
                {
                    let _ = self.attach_with_language(&file, None);
                }
            }
            return;
        };
        let mut candidates = Vec::new();
        let mut add = |file: std::path::PathBuf, folder: Option<&str>| {
            if let Some(format) = subtitle_format(&file)
                && let Some(tags) = suffix(stem, &file)
                && file != path
                && file.is_file()
                && (crate::ffmpeg::SUBTITLE_EXTENSIONS[format] != "idx"
                    || crate::ffmpeg::vobsub_pair(&file))
            {
                candidates.push((
                    tags.to_ascii_lowercase(),
                    format,
                    folder.map(str::to_owned),
                    file,
                ));
            }
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            if (name.eq_ignore_ascii_case("subs") || name.eq_ignore_ascii_case("subtitles"))
                && entry.file_type().is_ok_and(|kind| kind.is_dir())
            {
                let dir = path.with_file_name(&name);
                if let Ok(children) = dir.read_dir() {
                    for child in children.flatten() {
                        if child.file_type().is_ok_and(|kind| kind.is_file()) {
                            add(child.path(), name.to_str());
                        }
                    }
                }
            } else {
                add(path.with_file_name(name), None);
            }
        }
        // Exact stem first, then tags and format. Prefer adjacent files on ties.
        candidates.sort_unstable();
        for (tags, format, folder, file) in candidates {
            let start = self.subtitles.len();
            if self
                .attach_with_language(&file, Language::parse(&tags))
                .is_err()
            {
                continue;
            }
            for track in &mut self.subtitles[start..] {
                if tags.split('.').any(|tag| tag == "forced") {
                    track.disposition |= super::AV_DISPOSITION_FORCED;
                }
                if !tags.is_empty() && track.stream == -1 {
                    track.label = format!(
                        "{} · {} (external)",
                        suffix(stem, &file).unwrap_or(&tags),
                        crate::ffmpeg::SUBTITLE_EXTENSIONS[format]
                    );
                }
                if let Some(folder) = &folder {
                    track.label = format!("{folder}/{}", track.label);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_subtitle_tags_do_not_change_exact_stem_discovery() {
        let mut tracks = Tracks::default();
        for (name, expected) in [
            ("show.zh-Hant.SDH.srt", Some(Language::Traditional)),
            ("show.01.en.forced.ass", Some(Language::English)),
            ("It.srt", None),
            ("some.it.03.srt", None),
        ] {
            let i = tracks.attach(Path::new(name)).unwrap();
            assert_eq!(tracks.subtitles[i].language, expected);
        }
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("movie.it.srt");
        std::fs::write(&file, "").unwrap();
        tracks.discover(&file.with_extension("mkv"));
        let i = tracks.attach(&file).unwrap();
        assert_eq!(tracks.subtitles[i].language, None);
    }

    #[test]
    fn matching_subfolders_are_shallow_and_skip_symlinks() {
        let dir = tempfile::tempdir().unwrap();
        let path = |name: &str| dir.path().join(name);
        for folder in ["Subs/nested", "SUBTITLES", "extra"] {
            std::fs::create_dir_all(path(folder)).unwrap();
        }
        for name in [
            "Show.01.srt",
            "Subs/Show.01.srt",
            "Subs/Show.02.srt",
            "Subs/nested/Show.01.ass",
            "SUBTITLES/Show.01.zh-Hant.forced.ass",
            "extra/Show.01.vtt",
        ] {
            std::fs::write(path(name), "").unwrap();
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(path("Show.01.srt"), path("Subs/Show.01.it.srt")).unwrap();
        let mut tracks = Tracks::default();
        tracks.discover(&path("Show.01.mkv"));
        assert_eq!(tracks.subtitles.len(), 3);
        assert_eq!(tracks.subtitles[0].label, "Show.01.srt");
        assert_eq!(tracks.subtitles[1].label, "Subs/Show.01.srt");
        let tagged = &tracks.subtitles[2];
        assert_eq!(tagged.language, Some(Language::Traditional));
        assert_ne!(tagged.disposition & super::super::AV_DISPOSITION_FORCED, 0);
        assert_eq!(tracks.attach(&path("Subs/Show.01.srt")).unwrap(), 1);
    }

    #[test]
    fn sidecar_order_matching_and_manual_deduplication() {
        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str| dir.path().join(name);
        for name in [
            "剧.01.zh-Hans.SRT",
            "剧.01.en.forced.ass",
            "剧.01.vtt",
            "剧.01.srt",
            "剧.010.srt",
            "剧.02.srt",
            "剧.01.E02.srt",
            "剧.01.02.srt",
            "剧.01..srt",
            "剧.01.en.txt",
            "剧.01.pt_BR.sdh.srt",
        ] {
            std::fs::write(file(name), "").unwrap();
        }
        std::fs::create_dir(file("剧.01.fr.srt")).unwrap();
        let mut tracks = Tracks::default();
        tracks.discover(&file("剧.01.mkv"));
        assert_eq!(tracks.attach(&file("剧.01.zh-Hans.SRT")).unwrap(), 4);
        assert_eq!(
            tracks
                .subtitles
                .iter()
                .map(|t| t.label.as_str())
                .collect::<Vec<_>>(),
            [
                "剧.01.srt",
                "剧.01.vtt",
                "en.forced · ass (external)",
                "pt_BR.sdh · srt (external)",
                "zh-Hans · srt (external)"
            ]
        );
    }
}
