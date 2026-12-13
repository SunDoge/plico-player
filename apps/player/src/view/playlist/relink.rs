//! Repair only explicitly attached files that moved with a local movie.
//! Filesystem checks run on the playlist worker, never in the UI.
use super::*;
use std::path::{Component, Path};

impl Playlist {
    fn current_paths(&mut self) -> impl Iterator<Item = &mut PathBuf> {
        let i = self.current;
        self.subtitles
            .get_mut(&i)
            .into_iter()
            .flatten()
            .map(|attachment| &mut attachment.file)
            .chain(
                self.captions
                    .get_mut(&i)
                    .into_iter()
                    .flat_map(CaptionSetup::paths),
            )
            .chain(
                self.audio
                    .get_mut(&i)
                    .into_iter()
                    .flat_map(|audio| &mut audio.files),
            )
            .chain(self.danmaku.get_mut(&i))
    }
}

pub(in crate::view) struct Relink {
    old: PathBuf,
    paths: BTreeMap<PathBuf, PathBuf>,
}

impl Relink {
    pub fn snapshot(list: &mut Playlist, old: &Path) -> Self {
        let paths = list
            .current_paths()
            .map(|file| (file.clone(), PathBuf::new()))
            .collect();
        Self {
            old: old.to_owned(),
            paths,
        }
    }

    pub fn resolve(mut self, video: &Path) -> Self {
        self.paths.retain(|file, target| {
            let Some(path) = replacement(&self.old, video, file) else {
                return false;
            };
            *target = path;
            true
        });
        self
    }

    pub fn apply(self, list: &mut Playlist) {
        for file in list.current_paths() {
            if let Some(path) = self.paths.get(file) {
                file.clone_from(path);
            }
        }
    }
}

fn replacement(old: &Path, video: &Path, file: &Path) -> Option<PathBuf> {
    let (from, to) = (old.parent()?, video.parent()?);
    if from == to || from.parent().is_none() {
        return None;
    }
    let relative = file.strip_prefix(from).ok()?;
    if relative
        .components()
        .any(|c| !matches!(c, Component::Normal(_)))
    {
        return None;
    }
    // Don't redirect a valid attachment or silently replace one on a
    // permission error. Avoid following symlinks in the replacement tree.
    if std::fs::symlink_metadata(file).err()?.kind() != std::io::ErrorKind::NotFound {
        return None;
    }
    let mut target = to.to_owned();
    for component in relative.components() {
        target.push(component);
        if std::fs::symlink_metadata(&target).ok()?.is_symlink() {
            return None;
        }
    }
    (target != video && target.is_file()).then_some(target)
}

#[cfg(test)]
mod tests;
