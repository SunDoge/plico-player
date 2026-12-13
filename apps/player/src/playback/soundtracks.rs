//! Local soundtracks belong to a queue occurrence. Negative menu IDs are
//! allocated per decoder and cannot be used as persistent track identities.
use super::Snapshot;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Soundtracks {
    pub files: Vec<PathBuf>,
    pub selected: Choice,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub delay_ms: i32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Choice {
    #[default]
    Automatic,
    Off,
    Embedded(i32),
    External {
        file: usize,
        stream: i32,
    },
}

impl Soundtracks {
    pub fn capture(state: &Snapshot) -> Option<Self> {
        let mut saved = Self {
            delay_ms: state.audio_delay_ms,
            selected: state.audio.map_or(Choice::Off, Choice::Embedded),
            ..Default::default()
        };
        for track in &state.tracks.audio {
            let Some(path) = &track.external else {
                if Some(track.index) == state.audio {
                    saved.label = Some(track.label.clone());
                }
                continue;
            };
            #[cfg(unix)]
            let path = Path::new(
                <std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(path.as_bytes()),
            );
            #[cfg(not(unix))]
            let path = Path::new(path.to_str().ok()?);
            let file = saved
                .files
                .iter()
                .position(|p| p == path)
                .unwrap_or_else(|| {
                    saved.files.push(path.to_owned());
                    saved.files.len() - 1
                });
            if Some(track.index) == state.audio {
                // The filename is menu decoration, not part of the stream identity.
                saved.label = track
                    .label
                    .strip_prefix(path.file_name()?.to_string_lossy().as_ref())
                    .and_then(|label| label.strip_prefix(" · "))
                    .map(str::to_owned);
                saved.selected = Choice::External {
                    file,
                    stream: track.stream,
                };
            }
        }
        saved.valid().then_some(saved)
    }

    pub fn valid(&self) -> bool {
        self.files.len() <= 64
            && (-10_000..=10_000).contains(&self.delay_ms)
            && match self.selected {
                Choice::External { file, stream } => file < self.files.len() && stream >= 0,
                Choice::Embedded(index) => index >= 0,
                Choice::Automatic => !self.files.is_empty(),
                Choice::Off => true,
            }
    }

    // The outer Option distinguishes normal selection from explicit silence.
    pub fn initial_audio(&self, tracks: &crate::ffmpeg::Tracks) -> Option<Option<i32>> {
        match self.selected {
            Choice::Off if tracks.has_video => Some(None),
            Choice::Embedded(index) => {
                super::embedded_track(&tracks.audio, index, self.label.as_deref())
                    .map(|i| Some(tracks.audio[i].index))
            }
            _ => None,
        }
    }

    pub fn remove_missing(&mut self) {
        let mut old = 0;
        let mut kept = 0;
        self.files.retain(|path| {
            let exists = path.is_file();
            if let Choice::External { file, stream } = self.selected
                && file == old
            {
                self.selected = if exists {
                    Choice::External { file: kept, stream }
                } else {
                    self.delay_ms = 0;
                    Choice::Automatic
                };
            }
            old += 1;
            kept += usize::from(exists);
            exists
        });
    }
}
