//! Per-occurrence overrides. Resolve only against tracks already registered
//! by the decoder. A playlist cannot use this metadata to open a new file.
use super::*;
use crate::{ffmpeg::Track, subtitles::Timing};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct CaptionSetup(pub [Option<Selection>; 2]);

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct Selection {
    source: Source,
    timing: Timing,
    charset: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
enum Source {
    Off,
    Embedded {
        index: i32,
        label: String,
    },
    Sidecar(PathBuf),
    VobSub {
        file: PathBuf,
        stream: i32,
        language: Option<crate::language::Language>,
    },
}

impl CaptionSetup {
    pub fn valid(&self) -> bool {
        self.0.iter().flatten().all(|choice| {
            choice.timing.valid()
                && choice.charset.as_deref().is_none_or(|name| {
                    encoding_rs::Encoding::for_label_no_replacement(name.as_bytes()).is_some()
                })
                && match &choice.source {
                    Source::Off => true,
                    Source::Embedded { index, .. } => *index >= 0,
                    Source::VobSub { file, stream, .. } => {
                        *stream >= 0
                            && file
                                .extension()
                                .is_some_and(|ext| ext.eq_ignore_ascii_case("idx"))
                    }
                    Source::Sidecar(file) => crate::ffmpeg::subtitle_format(file).is_some(),
                }
        })
    }

    pub fn paths(&mut self) -> impl Iterator<Item = &mut PathBuf> {
        self.0
            .iter_mut()
            .flatten()
            .filter_map(|item| match &mut item.source {
                Source::Sidecar(path) | Source::VobSub { file: path, .. } => Some(path),
                _ => None,
            })
    }

    pub fn update(&mut self, s: &Snapshot, changed: [bool; 2]) {
        for (i, lane) in [&s.primary, &s.secondary].into_iter().enumerate() {
            if changed[i] {
                self.0[i] = Selection::capture(lane, &s.tracks.subtitles);
            }
        }
    }
}

impl Selection {
    fn capture(lane: &Subtitle, tracks: &[Track]) -> Option<Self> {
        let mut charset = None;
        let source = if let Some(index) = lane.track {
            let t = tracks.get(index)?;
            if t.download.is_some() {
                return None;
            }
            charset = t.charset.map(|e| e.name().to_owned());
            match &t.external {
                Some(file) if t.stream >= 0 => Source::VobSub {
                    file: file.to_str().ok()?.into(),
                    stream: t.stream,
                    language: t.language,
                },
                Some(file) => Source::Sidecar(file.to_str().ok()?.into()),
                None => Source::Embedded {
                    index: t.index,
                    label: t.label.clone(),
                },
            }
        } else {
            Source::Off
        };
        Some(Self {
            source,
            timing: lane.timing,
            charset,
        })
    }

    // None falls back to normal track discovery, Some(None) means explicit Off.
    pub fn resolve(&self, tracks: &[Track]) -> Option<Option<usize>> {
        match &self.source {
            Source::Off => Some(None),
            Source::Embedded { index, label } => {
                embedded_track(tracks, *index, Some(label)).map(Some)
            }
            Source::VobSub {
                file,
                stream,
                language,
            } => super::track_match::resolve(tracks, *stream, &|track| {
                track.language == *language
                    && track
                        .external
                        .as_ref()
                        .is_some_and(|path| path.as_bytes() == file.as_os_str().as_encoded_bytes())
            })
            .map(Some),
            Source::Sidecar(file) => tracks
                .iter()
                .position(|track| {
                    track
                        .external
                        .as_ref()
                        .is_some_and(|path| path.as_bytes() == file.as_os_str().as_encoded_bytes())
                })
                .map(Some),
        }
    }

    pub fn charset(&self) -> crate::subtitles::Charset {
        encoding_rs::Encoding::for_label_no_replacement(self.charset.as_deref()?.as_bytes())
    }
    pub fn timing(&self) -> Timing {
        self.timing
    }
}
