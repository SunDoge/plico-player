//! One decoded frame owns both fields. Keep its timestamps intact so a change
//! of mode can reselect the picture at the playhead without another decode.
use super::VideoFrame;
use crate::playback::Deinterlace;
use std::time::Duration;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Phase {
    #[default]
    Whole,
    First,
    Second,
}

impl VideoFrame {
    fn midpoint(self) -> i64 {
        self.pts.midpoint(self.end)
    }

    pub(crate) fn position(&self) -> Duration {
        let start = if self.phase == Phase::Second {
            self.midpoint()
        } else {
            self.pts
        };
        Duration::from_micros(start.max(0) as u64)
    }

    pub(crate) fn ends_at(&self) -> Duration {
        let end = if self.phase == Phase::First {
            self.midpoint()
        } else {
            self.end
        };
        Duration::from_micros(end.max(0) as u64)
    }

    pub(crate) fn first(mut self, mode: Deinterlace) -> Self {
        let split = match mode {
            Deinterlace::Auto => self.interlaced,
            Deinterlace::Off => false,
            Deinterlace::Top | Deinterlace::Bottom => true,
        };
        self.phase = if split && self.end.saturating_sub(self.pts) >= 2 {
            Phase::First
        } else {
            Phase::Whole
        };
        self
    }

    pub(crate) fn following(self) -> Option<Self> {
        (self.phase == Phase::First).then_some(Self {
            phase: Phase::Second,
            ..self
        })
    }

    pub(crate) fn at(self, mode: Deinterlace, at: Duration) -> Self {
        let first = self.first(mode);
        if at >= first.ends_at() {
            first.following().unwrap_or(first)
        } else {
            first
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_boundaries_cover_the_source_interval_exactly() {
        let frame = VideoFrame {
            pts: 1_000_000,
            end: 1_033_367,
            interlaced: true,
            ..Default::default()
        };
        let first = frame.first(Deinterlace::Auto);
        let second = first.following().unwrap();
        assert_eq!(first.position(), frame.position());
        assert_eq!(first.ends_at(), second.position());
        assert_eq!(second.ends_at(), frame.ends_at());
        assert!(second.following().is_none());
        let woven = second.at(Deinterlace::Off, second.position());
        assert_eq!(woven.position(), frame.position());
        assert_eq!(woven.ends_at(), frame.ends_at());
        assert!(woven.following().is_none());
        assert_eq!(
            woven.at(Deinterlace::Auto, second.position()).position(),
            second.position()
        );
    }
}
