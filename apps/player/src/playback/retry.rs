use super::*;
use crate::ffmpeg::{Track, Tracks};

pub(crate) struct RetryPoint {
    pub transport: (Duration, bool),
    pub settings: Option<Arc<Retry>>,
}

// Only metadata survives reopening. Never retain a decoded frame, GPU lease,
// subtitle bitmap, cover art or the old demuxer while the new one starts.
pub(crate) struct Retry {
    audio: Option<Track>,
    subtitles: [Option<Track>; 2],
    external_audio: Vec<Track>,
    external_subs: Vec<Track>,
    pub delays: [i32; 2],
    pub audio_delay: i32,
    pub geometry: VideoSettings,
    region: Loop,
}

impl Playback {
    pub(crate) fn retry_point(&self) -> Option<RetryPoint> {
        self.io.as_ref()?;
        let events = self.events.lock().unwrap();
        let s = &events.snapshot;
        let playing = if s.state == State::Failed {
            s.resume_after_failure
        } else if s.buffering {
            s.wants_playback
        } else {
            return None;
        };
        // A failed probe (e.g. HTTP 503) has no choices of its own.
        let (position, settings) = if s.frame.is_none() && !s.music() {
            (self.initial_position, self.retry.clone())
        } else {
            let position = if s.seekable {
                s.position
            } else {
                Duration::ZERO
            };
            (position, Some(Arc::new(Retry::capture(s))))
        };
        Some(RetryPoint {
            transport: (position, playing),
            settings,
        })
    }
}

fn external(tracks: &[Track]) -> Vec<Track> {
    tracks
        .iter()
        .filter(|t| t.external.is_some())
        .cloned()
        .collect()
}

// Stream indices are scoped to an input. Resolve metadata first, using the
// previous stream number only to break ties between equivalent descriptions.
fn locate(saved: &Track, tracks: &[Track]) -> Option<usize> {
    let mut matches = tracks.iter().enumerate().filter(|(_, t)| {
        t.external == saved.external
            && t.language == saved.language
            && t.label == saved.label
            && t.audio_format == saved.audio_format
    });
    let (first, track) = matches.next()?;
    if track.stream == saved.stream || matches.clone().next().is_none() {
        return Some(first);
    }
    matches
        .find(|(_, t)| t.stream == saved.stream)
        .map(|(i, _)| i)
}

impl Retry {
    fn capture(s: &Snapshot) -> Self {
        let lanes = [&s.primary, &s.secondary];
        Self {
            audio: s
                .tracks
                .audio
                .iter()
                .find(|t| Some(t.index) == s.audio)
                .cloned(),
            subtitles: lanes
                .map(|lane| lane.track.and_then(|i| s.tracks.subtitles.get(i)).cloned()),
            external_audio: external(&s.tracks.audio),
            external_subs: external(&s.tracks.subtitles),
            delays: lanes.map(|lane| lane.delay_ms),
            audio_delay: s.audio_delay_ms,
            geometry: s.geometry,
            region: s.region,
        }
    }

    pub fn restore_files(&self, tracks: &mut Tracks, seekable: bool) {
        if seekable && tracks.has_video {
            tracks.audio.extend_from_slice(&self.external_audio);
        }
        tracks.subtitles.extend_from_slice(&self.external_subs);
    }

    pub fn audio(&self, tracks: &Tracks, fallback: Option<i32>) -> Option<i32> {
        match &self.audio {
            None if tracks.has_video => None,
            Some(saved) => locate(saved, &tracks.audio)
                .map(|i| tracks.audio[i].index)
                .or(fallback),
            None => fallback,
        }
    }

    pub fn subtitle(&self, lane: Lane, tracks: &Tracks) -> Option<usize> {
        locate(self.subtitles[lane as usize].as_ref()?, &tracks.subtitles)
    }

    pub fn region(&self, seekable: bool, duration: Option<Duration>) -> Loop {
        match (seekable, self.region) {
            (true, Loop::Start(a)) if duration.is_none_or(|d| a < d) => self.region,
            (true, Loop::Range(_, b)) if duration.is_none_or(|d| b <= d) => self.region,
            _ => Loop::Off,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_tracks_stay_off_and_loop_requires_valid_bounds() {
        let tracks = Tracks {
            has_video: true,
            ..Default::default()
        };
        let saved = Retry::capture(&Snapshot {
            tracks: Arc::new(tracks.clone()),
            region: Loop::Range(Duration::from_secs(1), Duration::from_secs(3)),
            ..Default::default()
        });
        assert_eq!(saved.audio(&tracks, Some(2)), None);
        assert_eq!(saved.subtitle(Lane::Primary, &tracks), None);
        assert!(matches!(saved.region(false, None), Loop::Off));
        assert!(matches!(
            saved.region(true, Some(Duration::from_secs(2))),
            Loop::Off
        ));
        assert!(matches!(
            saved.region(true, Some(Duration::from_secs(3))),
            Loop::Range(..)
        ));
        // An audio-only replacement still needs a playable stream.
        assert_eq!(saved.audio(&Tracks::default(), Some(2)), Some(2));
    }
}
