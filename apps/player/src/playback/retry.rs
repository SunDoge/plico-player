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
    pub soundtracks: Option<Soundtracks>,
    external_subs: Vec<Track>,
    pub timings: [crate::subtitles::Timing; 2],
    pub geometry: VideoSettings,
    pub angle: Option<VideoChoice>,
    region: Loop,
}

impl Playback {
    pub(crate) fn retry_point(&self) -> Option<RetryPoint> {
        self.checkpoint(false)
    }
    pub(crate) fn stream_checkpoint(&self) -> Option<RetryPoint> {
        self.io.as_ref()?;
        self.checkpoint(true)
    }
    fn checkpoint(&self, allow_active: bool) -> Option<RetryPoint> {
        let events = self.events.lock().unwrap();
        let s = &events.snapshot;
        let playing = if s.state == State::Failed {
            s.resume_after_failure
        } else if allow_active || (self.io.is_some() && s.buffering) {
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

fn locate(saved: &Track, tracks: &[Track]) -> Option<usize> {
    super::track_match::resolve(tracks, saved.stream, &|t| {
        t.external == saved.external
            && t.language == saved.language
            && t.label == saved.label
            && t.audio_format == saved.audio_format
    })
}

impl Retry {
    pub(crate) fn capture(s: &Snapshot) -> Self {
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
            soundtracks: Soundtracks::capture(s),
            external_subs: external(&s.tracks.subtitles),
            timings: lanes.map(|lane| lane.timing),
            geometry: s.geometry,
            angle: VideoChoice::capture(&s.tracks),
            region: s.region,
        }
    }

    pub fn restore_files(&self, tracks: &mut Tracks) {
        tracks.subtitles.extend_from_slice(&self.external_subs);
    }

    // An unmatched selection falls back to language preferences without
    // applying the former track's delay. External files are probed afresh.
    pub fn audio(&self, tracks: &Tracks) -> Option<Option<i32>> {
        match &self.audio {
            None if tracks.has_video => Some(None),
            Some(saved) => locate(saved, &tracks.audio).map(|i| Some(tracks.audio[i].index)),
            None => None,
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
        assert_eq!(saved.audio(&tracks), Some(None));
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
        assert_eq!(saved.audio(&Tracks::default()), None);
    }
}
