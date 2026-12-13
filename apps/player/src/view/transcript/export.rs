//! Freeze the full index and offset when the save dialog opens.
use super::{Arc, Cue, Timing};
use std::{
    io::{BufWriter, Write},
    path::Path,
};

pub(in crate::view) struct Srt {
    pub(super) cues: Arc<Vec<Cue>>,
    pub(super) timing: Timing,
}

fn timestamp(ms: u128) -> String {
    format!(
        "{:02}:{:02}:{:02},{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}

impl Srt {
    pub(in crate::view) fn save(self, path: &Path) -> Result<(), String> {
        crate::view::capture::write_subtitle(path, "srt", |out| self.write(BufWriter::new(out)))
    }

    fn write(&self, mut out: impl Write) -> std::io::Result<()> {
        let mut number = 0;
        for cue in self.cues.iter() {
            if cue.picture {
                return Err(std::io::Error::other(
                    "Picture subtitles cannot be saved as text",
                ));
            }
            let start = self.timing.media(cue.start).as_millis();
            let end = self.timing.media(cue.end).as_millis();
            if end <= start || cue.text.trim().is_empty() {
                continue;
            }
            number += 1;
            writeln!(out, "{number}\n{} --> {}", timestamp(start), timestamp(end))?;
            for line in cue.text.lines().filter(|line| !line.trim().is_empty()) {
                writeln!(out, "{line}")?;
            }
            writeln!(out)?;
        }
        if number == 0 {
            return Err(std::io::Error::other(
                "No subtitles remain after timing adjustment",
            ));
        }
        out.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ffmpeg::Captions;
    use crate::view::*;
    use std::ffi::CString;

    fn cue(start: u64, end: u64, text: &str) -> Cue {
        Cue {
            start: Duration::from_millis(start),
            end: Duration::from_millis(end),
            text: text.into(),
            picture: false,
        }
    }

    #[test]
    fn export_round_trip_through_save_dialog_and_ffmpeg() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("copy");
        let mut view = PlayerView::default();
        view.path = Some("movie.mp4".into());
        let track = Srt {
            timing: Timing::default().adjusted(Some(-1250)),
            cues: Arc::new(vec![
                cue(100, 1200, "removed"),
                cue(500, 3000, "First\n字幕"),
                cue(3750, 5250, "Second"),
            ]),
        };
        view.apply(Action::SaveSubtitles(track));
        let request = view.take_effect().unwrap();
        let EffectPayload::DialogSave(dialog) = &request.payload else {
            panic!()
        };
        assert_eq!(dialog.default_name.as_deref(), Some("movie-synced.srt"));
        view.clear_transcript();
        view.complete_effect(EffectCompletion {
            id: request.id,
            op: request.payload.op(),
            result: EffectResult::DialogPaths(Some(vec![path.to_string_lossy().into_owned()])),
        });
        drop(view);
        let file = CString::new(path.with_extension("srt").to_str().unwrap()).unwrap();
        let cues = Captions::index(&file, -1, None, &Default::default()).unwrap();
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0].start, Duration::ZERO);
        assert_eq!(cues[0].end, Duration::from_millis(1750));
        assert_eq!(&*cues[0].text, "First\n字幕");
        assert_eq!(cues[1].start, Duration::from_millis(2500));
        assert_eq!(cues[1].end, Duration::from_secs(4));
    }

    #[test]
    fn no_overwrite_empty_or_picture_tracks() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("original.srt");
        std::fs::write(&path, "original").unwrap();
        let track = |line| Srt {
            timing: Timing::default().adjusted(Some(500)),
            cues: Arc::new(vec![line]),
        };
        assert!(track(cue(0, 1000, "new")).save(&path).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "original");
        let copy = dir.path().join("picture.srt");
        assert!(
            track(Cue {
                picture: true,
                ..cue(0, 1000, "Picture subtitle")
            })
            .save(&copy)
            .is_err()
        );
        assert!(track(cue(0, 1000, " ")).save(&copy).is_err());
        assert!(!copy.exists());
        let mut buf = Vec::new();
        track(cue(3599750, 3601200, "Hello"))
            .write(&mut buf)
            .unwrap();
        assert_eq!(
            String::from_utf8(buf).unwrap(),
            "1\n01:00:00,250 --> 01:00:01,700\nHello\n\n"
        );
    }
}
