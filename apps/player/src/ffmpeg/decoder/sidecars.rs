use super::Tracks;
use crate::ffmpeg::subtitle_format;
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
                if file != path && file.is_file() {
                    let _ = self.attach(&file);
                }
            }
            return;
        };
        let mut candidates = Vec::new();
        for entry in entries.flatten() {
            let file = path.with_file_name(entry.file_name());
            if let Some(format) = subtitle_format(&file)
                && let Some(tags) = suffix(stem, &file)
                && file != path
                && file.is_file()
            {
                candidates.push((tags.to_ascii_lowercase(), format, file));
            }
        }
        // Empty tags sort first, followed by language and format preference.
        candidates.sort_unstable();
        for (tags, format, file) in candidates {
            if let Ok(i) = self.attach(&file)
                && !tags.is_empty()
            {
                if tags.split('.').any(|tag| tag == "forced") {
                    self.subtitles[i].disposition |= super::AV_DISPOSITION_FORCED;
                }
                self.subtitles[i].language = crate::language::Language::parse(&tags);
                self.subtitles[i].label = format!(
                    "{} · {} (external)",
                    suffix(stem, &file).unwrap_or(&tags),
                    crate::ffmpeg::SUBTITLE_EXTENSIONS[format]
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
