use super::*;
use plico_renderer::{GesturePhase, WheelDeltaMode, WheelEvent};

// Some hosts only send Changed events. A quiet interval ends those gestures
// even while playback is paused and the window is otherwise asleep.
const QUIET: Duration = Duration::from_millis(125);

#[derive(Default)]
pub(super) struct Scroll {
    horizontal: Option<(bool, Duration)>,
    volume: f64,
    seek: Option<(Duration, Duration)>,
}

#[derive(Clone, Copy)]
pub(super) struct Timeline {
    pub position: Duration,
    pub duration: Duration,
    pub interval: u8,
}

impl Scroll {
    pub fn cancel_seek(&mut self) {
        self.seek = None;
    }

    pub fn cancel(&mut self) {
        *self = Self::default();
    }

    pub fn wheel(
        &mut self,
        ev: &WheelEvent,
        now: Duration,
        timeline: Option<Timeline>,
    ) -> EventResult {
        let precise = ev.delta_mode == WheelDeltaMode::Pixel;
        if ev.phase == GesturePhase::Cancelled {
            self.cancel();
            return EventResult::REBUILD;
        }
        let end = ev.phase == GesturePhase::Ended;
        if ev.delta_x == 0. && ev.delta_y == 0. {
            if end {
                self.horizontal = None;
                self.volume = 0.;
                if let Some((_, deadline)) = &mut self.seek {
                    *deadline = now;
                    return EventResult::REBUILD;
                }
            }
            return EventResult::IGNORED;
        }

        let shift = ev.modifiers.contains(Modifiers::SHIFT);
        let sideways = ev.delta_x.abs() > ev.delta_y.abs();
        // Lock the dominant axis for a continuous swipe. Ordinary mouse
        // notches can change direction or modifiers with every event.
        let horizontal = shift
            || match self.horizontal {
                Some((axis, until))
                    if precise && now < until && ev.phase != GesturePhase::Started =>
                {
                    axis
                }
                _ => sideways,
            };
        self.horizontal = (precise && !end).then_some((horizontal, now + QUIET));
        if !horizontal {
            self.volume -= ev.delta_y;
            return if self.volume.abs() >= WHEEL_LINE_DELTA {
                EventResult::REBUILD
            } else {
                EventResult::HANDLED
            };
        }
        let Some(timeline) = timeline else {
            return EventResult::IGNORED;
        };
        self.volume = 0.;
        let dx = if shift && !sideways {
            -ev.delta_y
        } else {
            ev.delta_x
        };
        let current = self.seek.map_or(timeline.position, |s| s.0);
        let seconds = current.as_secs_f64() + dx / WHEEL_LINE_DELTA * f64::from(timeline.interval);
        let target = Duration::from_secs_f64(seconds.clamp(0., timeline.duration.as_secs_f64()));
        self.seek = Some((target, if end { now } else { now + QUIET }));
        EventResult::REBUILD
    }

    pub fn sample(&mut self, now: Duration, response: &mut Response) {
        let steps = (self.volume / WHEEL_LINE_DELTA).trunc();
        self.volume %= WHEEL_LINE_DELTA;
        response.volume = steps.clamp(-20., 20.) as i16 * 5;
        if let Some((position, deadline)) = self.seek {
            if now >= deadline {
                self.seek = None;
                response.seek = Some(position);
            } else {
                response.preview = Some(position);
                response.deadline = Some(response.deadline.map_or(deadline, |d| d.min(deadline)));
            }
        }
    }
}
