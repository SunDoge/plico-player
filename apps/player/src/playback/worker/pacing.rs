//! Keep one decoded frame ready and wake at its media deadline. The audio
//! queue and timed captions still get a tick at least every TICK while idle.
use super::*;

impl Session<'_> {
    pub(super) fn next_wait(&self) -> Duration {
        if self.video.is_none() || self.eof || (!self.playing && !self.preview) {
            return TICK;
        }
        let Some(next) = self.pending.as_ref() else {
            // Refill immediately after rendering, or continue bounded seek
            // preroll / catch-up after yielding to queued transport commands.
            return Duration::ZERO;
        };
        let due = next.position().saturating_sub(self.position);
        wait_for_frame(due, self.speed, self.wall.elapsed(), self.audio.is_some())
    }
}

fn wait_for_frame(due: Duration, speed: Speed, work: Duration, audio: bool) -> Duration {
    // due is in media time. Work since the last clock sample is wall time.
    let delay = due.div_f64(speed.factor()).saturating_sub(work).min(TICK);
    if audio {
        // CPAL can temporarily stop advancing during an underrun. Don't
        // spin on a frame that's just beyond its last supplied sample.
        delay.max(Duration::from_micros(250))
    } else {
        delay
    }
}

pub(super) fn expired(frame: &VideoFrame, position: Duration) -> bool {
    // A long-duration frame can still cover the playhead after a stall.
    let start = frame.position();
    let end = frame.ends_at();
    let span = end.saturating_sub(start);
    // Limit catch-up to two source intervals on high-rate media. Preserve
    // the old tolerance when the demuxer provides no usable duration.
    let budget = if span.is_zero() {
        FRAME_LATENESS
    } else {
        span.saturating_mul(2).min(FRAME_LATENESS)
    };
    position >= end && position.saturating_sub(start) > budget
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_deadline_subtracts_work_after_speed_conversion() {
        let ms = Duration::from_millis;
        assert_eq!(wait_for_frame(ms(8), Speed::NORMAL, ms(2), false), ms(6));
        assert_eq!(wait_for_frame(ms(8), Speed::DOUBLE, ms(2), false), ms(2));
        assert_eq!(wait_for_frame(ms(8), Speed::HALF, ms(2), false), TICK);
        assert_eq!(wait_for_frame(ms(8), Speed::DOUBLE, ms(5), false), ms(0));
        assert!(wait_for_frame(ms(8), Speed::DOUBLE, ms(5), true) > Duration::ZERO);
    }

    #[test]
    fn long_frames_remain_valid_through_their_display_interval() {
        let frame = VideoFrame {
            pts: 25_000,
            end: 225_000,
            ..Default::default()
        };
        assert!(!expired(&frame, Duration::from_millis(224)));
        assert!(expired(&frame, Duration::from_millis(225)));
        let short = VideoFrame {
            end: 42_000,
            ..frame
        };
        assert!(!expired(&short, Duration::from_millis(49)));
        assert!(expired(&short, Duration::from_millis(60)));
        let unknown = VideoFrame {
            end: 25_000,
            ..short
        };
        assert!(!expired(&unknown, Duration::from_millis(60)));
        assert!(expired(&unknown, Duration::from_millis(120)));
    }
}
