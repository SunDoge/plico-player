//! Opt-in, clean-exit session. Keep duplicate occurrences and per-entry
//! subtitles together. Never persist even part of a mixed network queue.
use super::*;
use plico_platform::preferences::Preferences;
use std::path::Path;

const KEY: &str = "local-playlist-v1";
const LIMIT: usize = 1000;

fn local(path: &Path) -> bool {
    path.is_absolute()
        && path
            .to_str()
            .is_some_and(|s| !s.starts_with("//") && !s.starts_with(r"\\") && !s.contains("://"))
}

fn valid_audio(tracks: &Soundtracks) -> bool {
    tracks.valid()
        && tracks
            .files
            .iter()
            .all(|file| local(file) && files::media(file))
}

fn valid_subtitles(tracks: &[Attachment]) -> bool {
    tracks.len() <= 64
        && tracks
            .iter()
            .all(|a| local(&a.file) && crate::ffmpeg::subtitle_format(&a.file).is_some())
}

impl crate::history::Choices {
    fn valid(&mut self) -> bool {
        self.captions.valid()
            && self.captions.paths().all(|file| local(file))
            && valid_subtitles(&self.subtitles)
            && self.audio.as_ref().is_none_or(valid_audio)
            && self
                .angle
                .as_ref()
                .is_none_or(crate::playback::VideoChoice::valid)
    }
}

impl PlayerView {
    pub(in crate::view) fn save_recent_tracks(&mut self) {
        let Some(path) = self.path.as_deref() else {
            return;
        };
        if !self.history.enabled() || !local(path) || !self.list.current_matches(path) {
            return;
        }
        let mut choices = crate::history::Choices {
            captions: self.list.current_captions(),
            subtitles: self.list.current_subtitles().to_vec(),
            audio: self.list.current_soundtracks(path),
            angle: self.list.current_angle(path),
        };
        if choices.valid() {
            self.history.set_choices(path, choices);
        }
    }

    pub(in crate::view) fn open_recent(&mut self, path: PathBuf) {
        let Some(mut choices) = self.history.choices(&path).cloned() else {
            return self.accept_files(vec![path], false);
        };
        if !local(&path)
            || !files::media(&path)
            || !choices.valid()
            || self.queue_task.is_some()
            || self.list_review.is_some()
        {
            return self.accept_files(vec![path], false);
        }
        let mut batch = Batch::from(vec![path]);
        batch.captions.insert(0, choices.captions);
        batch.subtitles.insert(0, choices.subtitles);
        if let Some(audio) = choices.audio {
            batch.audio.insert(0, audio);
        }
        if let Some(angle) = choices.angle {
            batch.angles.insert(0, angle);
        }
        self.install_files(batch, false);
        self.discover_series();
    }
}

impl Playlist {
    fn restorable(&self) -> bool {
        let len = self.files.len();
        len <= LIMIT
            && self.current < len
            && self
                .shuffle
                .as_ref()
                .is_none_or(|order| order.valid_for(len))
            && self.files.iter().all(|p| local(p) && files::media(p))
            && self
                .captions
                .iter()
                .all(|(&i, setup)| i < len && setup.valid())
            && self
                .audio
                .iter()
                .all(|(&i, tracks)| i < len && valid_audio(tracks))
            && self.danmaku.iter().all(|(&i, file)| {
                i < len && files::is_video(&self.files[i]) && local(file) && files::is_xml(file)
            })
            && self
                .subtitles
                .iter()
                .all(|(&i, tracks)| i < len && valid_subtitles(tracks))
    }
}

pub(super) fn load(store: &Preferences) -> Result<Option<Box<Playlist>>, String> {
    let Some(mut list) = store.get::<Box<Playlist>>(KEY) else {
        return Ok(None);
    };
    if !list.restorable() {
        return Err("Invalid saved playlist".into());
    }
    if !list.languages.valid() {
        list.languages = Default::default();
    }
    // Invalid picture data should not prevent restoring the rest of the queue.
    list.angles
        .retain(|&i, angle| i < list.files.len() && angle.valid());
    list.pictures
        .retain(|&i, picture| i < list.files.len() && picture.valid());
    let mut map = Vec::with_capacity(list.files.len());
    let mut kept = 0;
    list.files.retain(|path| {
        let available = path.is_file();
        map.push(available.then_some(kept));
        kept += usize::from(available);
        available
    });
    if kept == 0 {
        return Err("No files from the last playlist are available".into());
    }
    // If the active item is missing, prefer the next surviving occurrence.
    let current_missing = map[list.current].is_none();
    list.current = map[list.current..]
        .iter()
        .flatten()
        .next()
        .copied()
        .unwrap_or(kept - 1);
    list.remap_entries(|i| map[i]);
    if current_missing && let Some(shuffle) = &mut list.shuffle {
        // The replacement is already playing. It may still be queued.
        shuffle.remap(|i| (i != list.current).then_some(i));
    }
    list.audio.retain(|_, tracks| {
        tracks.remove_missing();
        tracks.valid()
    });
    list.danmaku.retain(|_, path| path.is_file());
    for tracks in list.subtitles.values_mut() {
        tracks.retain(|a| a.file.is_file());
    }
    Ok(Some(list))
}

impl PlayerView {
    pub(in crate::view) fn can_restore_playlist(&self) -> bool {
        self.settings.restore_playlist && self.history.enabled() && !self.suppress_playlist_save
    }

    pub(in crate::view) fn restore_playlist_session(&mut self) {
        if self.can_restore_playlist()
            && let Some(store) = &self.key_store
        {
            self.queue_job(jobs::Job::Restore(store.clone()));
        }
    }

    pub(in crate::view) fn clear_playlist_session(&mut self) {
        self.suppress_playlist_save = true;
        if let Some(store) = &self.key_store
            && store.keys().iter().any(|key| key == KEY)
            && let Err(error) = store.delete(KEY)
        {
            self.load_error = Some(error.to_string());
        }
    }

    pub(in crate::view) fn save_playlist_session(&mut self) {
        // Surface teardown can stop the decoder before the view is dropped.
        // The selected path survives until the queue itself is dismissed.
        if !self.can_restore_playlist() || self.path.is_none() {
            return;
        }
        if self.list.files.len() > LIMIT {
            self.clear_playlist_session();
            return;
        }
        for file in &mut self.list.files {
            if crate::media::is_url(file) {
                self.clear_playlist_session();
                return;
            }
            if file.is_relative()
                && let Ok(path) = std::path::absolute(&*file)
            {
                *file = path;
            }
        }
        if !self.list.restorable() {
            self.clear_playlist_session();
        } else if let Some(store) = &self.key_store
            && let Err(error) = store.set(KEY, &self.list)
        {
            eprintln!("Could not save local playlist: {error}");
        }
    }
}

#[cfg(test)]
mod tests;
