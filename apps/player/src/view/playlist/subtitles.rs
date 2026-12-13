//! Explicit sidecars belong to queue occurrences, even when two entries
//! refer to the same movie. Never redirect an append to the live decoder.
use super::*;
use std::{collections::HashMap, ffi::OsStr, path::Path};

impl PlayerView {
    pub(in crate::view) fn install_files(&mut self, batch: Batch, append: bool) {
        let Batch {
            files: media,
            subtitles,
            loose,
            missing,
        } = batch;
        if media.is_empty() {
            if let Some(playback) = &self.playback {
                for path in loose {
                    playback.attach(Lane::Primary, absolute(path));
                }
            } else if !loose.is_empty() {
                self.load_error = Some("Open a media file before adding subtitles.".into());
            }
            return;
        }
        self.series_scan = None;
        let start = if append && !self.list.files.is_empty() {
            let start = self.list.files.len();
            self.list.append(media);
            start
        } else {
            if self.panel == Some(Panel::Recent) {
                self.panel = None;
            }
            self.list.replace(media);
            0
        };
        self.list.subtitles.extend(
            subtitles
                .into_iter()
                .map(|(index, tracks)| (start + index, tracks)),
        );
        let skipped = missing + self.list.pair_subtitles(start, loose);
        if start == 0 {
            self.select(0);
        }
        if skipped > 0 && self.load_error.is_none() {
            self.load_error = Some(format!(
                "Skipped {skipped} missing or unmatched subtitle file(s). Drop them onto the intended video."
            ));
        }
    }
}

fn absolute(path: PathBuf) -> PathBuf {
    std::path::absolute(&path).unwrap_or(path)
}

impl Playlist {
    pub(in crate::view) fn remember_subtitles(&mut self, attachments: Vec<Attachment>) {
        if attachments.is_empty() || self.current >= self.files.len() {
            return;
        }
        let tracks = self.subtitles.entry(self.current).or_default();
        for attachment in attachments {
            tracks.retain(|prev| prev.file != attachment.file);
            tracks.push(attachment);
        }
    }

    pub(in crate::view) fn current_subtitles(&self) -> &[Attachment] {
        self.subtitles.get(&self.current).map_or(&[], Vec::as_slice)
    }

    fn pair_subtitles(&mut self, start: usize, subtitles: Vec<PathBuf>) -> usize {
        if subtitles.is_empty() {
            return 0;
        }
        let batch = &self.files[start..];
        if batch.len() == 1 {
            self.subtitles
                .entry(start)
                .or_default()
                .extend(subtitles.into_iter().map(absolute).map(Attachment::primary));
            return 0;
        }
        let mut stems = HashMap::new();
        let mut siblings = HashMap::new();
        for (i, media) in batch.iter().enumerate() {
            if !crate::media::is_url(media)
                && let Some(stem) = media.file_stem()
            {
                // None records ambiguity. Avoid scanning repeated titles per subtitle.
                stems
                    .entry(stem)
                    .and_modify(|v| *v = None)
                    .or_insert(Some(start + i));
                siblings
                    .entry((media.parent(), stem))
                    .and_modify(|v| *v = None)
                    .or_insert(Some(start + i));
            }
        }
        let mut skipped = 0;
        for file in subtitles {
            let index = matching_stem(&stems, &file).and_then(|stem| {
                stems[stem].or_else(|| siblings.get(&(file.parent(), stem)).copied().flatten())
            });
            let Some(index) = index else {
                skipped += 1;
                continue;
            };
            self.subtitles
                .entry(index)
                .or_default()
                .push(Attachment::primary(absolute(file)));
        }
        skipped
    }
}

// Prefer an exact stem over a shorter title with a language suffix.
fn matching_stem<'a>(stems: &HashMap<&OsStr, Option<usize>>, file: &'a Path) -> Option<&'a OsStr> {
    let stem = file.file_stem()?;
    if stems.contains_key(stem) {
        return Some(stem);
    }
    let name = stem.to_str()?;
    for (dot, _) in name.rmatch_indices('.') {
        let prefix = &name[..dot];
        if stems.contains_key(OsStr::new(prefix))
            && crate::ffmpeg::subtitle_suffix(prefix, file).is_some()
        {
            return Some(OsStr::new(prefix));
        }
    }
    None
}

#[cfg(test)]
mod tests;
