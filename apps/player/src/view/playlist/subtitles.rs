//! Explicit sidecars belong to queue occurrences, even when two entries
//! refer to the same movie. Never redirect an append to the live decoder.
use super::*;
use std::{collections::HashMap, ffi::OsStr, path::Path};

impl PlayerView {
    pub(in crate::view) fn install_files(&mut self, batch: Batch, append: bool) {
        self.install_batch(batch, append, None);
    }

    pub(in crate::view) fn install_web(&mut self, path: PathBuf, entry: WebEntry, append: bool) {
        if self.queue_task.is_some() || self.list_review.is_some() {
            self.load_error = Some("A playlist operation is still running".into());
            return;
        }
        self.load_error = None;
        self.install_batch(vec![path].into(), append, Some(entry));
    }

    fn install_batch(&mut self, batch: Batch, append: bool, web: Option<WebEntry>) {
        let Batch {
            files: media,
            languages,
            angles,
            pictures,
            captions,
            audio,
            subtitles,
            danmaku,
            loose,
            missing,
        } = batch;
        if media.is_empty() {
            if let Some(playback) = &self.playback {
                // Validate before sending anything to the live decoder.
                let mut xml = loose.iter().filter(|path| files::is_xml(path));
                let first = xml.next();
                if xml.next().is_some() {
                    self.load_error = Some("Choose one danmaku XML per video.".into());
                    return;
                }
                for path in loose.iter().filter(|path| !files::is_xml(path)) {
                    playback.attach(Lane::Primary, absolute(path.clone()));
                }
                if let Some(file) = first {
                    self.load_xml(absolute(file.clone()));
                }
            } else if !loose.is_empty() {
                self.load_error =
                    Some("Open a media file before adding subtitles or danmaku.".into());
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
            self.suppress_playlist_save = false;
            self.list.replace(media);
            self.list.languages = languages;
            0
        };
        if let Some(entry) = web {
            self.list.web.insert(start, entry);
        }
        fn install<T>(dest: &mut BTreeMap<usize, T>, start: usize, entries: BTreeMap<usize, T>) {
            dest.extend(
                entries
                    .into_iter()
                    .map(|(index, value)| (start + index, value)),
            );
        }
        install(&mut self.list.angles, start, angles);
        install(&mut self.list.pictures, start, pictures);
        install(&mut self.list.captions, start, captions);
        install(&mut self.list.audio, start, audio);
        install(&mut self.list.subtitles, start, subtitles);
        install(&mut self.list.danmaku, start, danmaku);
        let skipped = missing + self.list.pair_sidecars(start, loose);
        if start == 0 {
            // Only a new queue follows Pause on open. Start the decoder in
            // that state so audio cannot leak before the first frame.
            self.initial_open = false;
            self.open_session(
                self.list.files[0].clone(),
                None,
                !self.settings.pause_on_open,
                None,
            );
        }
        if skipped > 0 && self.load_error.is_none() {
            self.load_error = Some(format!(
                "Skipped {skipped} missing or unmatched audio, subtitle or danmaku file(s)."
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

    fn pair_sidecars(&mut self, start: usize, sidecars: Vec<PathBuf>) -> usize {
        if sidecars.is_empty() {
            return 0;
        }
        let batch = &self.files[start..];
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
        for file in sidecars {
            let xml = files::is_xml(&file);
            let index = if batch.len() == 1 {
                Some(start)
            } else {
                matching_stem(&stems, &file).and_then(|stem| {
                    stems[stem].or_else(|| siblings.get(&(file.parent(), stem)).copied().flatten())
                })
            };
            let Some(index) = index else {
                skipped += 1;
                continue;
            };
            if xml {
                let video = &self.files[index];
                if files::is_video(video)
                    && !crate::media::is_url(video)
                    && let std::collections::btree_map::Entry::Vacant(slot) =
                        self.danmaku.entry(index)
                {
                    slot.insert(absolute(file));
                } else {
                    skipped += 1;
                }
                continue;
            }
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
    if files::is_xml(file) {
        let path = Path::new(stem);
        return path
            .extension()?
            .eq_ignore_ascii_case("danmaku")
            .then(|| path.file_stem())
            .flatten()
            .filter(|s| stems.contains_key(s));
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
