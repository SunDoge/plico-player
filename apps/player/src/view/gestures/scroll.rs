use super::*;
use plico_renderer::{GesturePhase, WheelDeltaMode, WheelEvent};

// Some hosts only send Changed events. A quiet interval ends those gestures
// even while playback is paused and the window is otherwise asleep.
const QUIET: Duration = Duration::from_millis(125);

#[derive(Default)]
pub(super) struct Scroll {
    horizontal: Option<(bool, Duration)>,
    volume: f64,
    zoom: f64,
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

#[derive(Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(in crate::view) enum WheelAction {
    #[default]
    Volume,
    Seek,
    Zoom,
    Off,
}

impl WheelAction {
    pub const OPTIONS: [(Self, &'static str); 4] = [
        (Self::Volume, "Volume"),
        (Self::Seek, "Seek"),
        (Self::Zoom, "Zoom"),
        (Self::Off, "Off"),
    ];
}

impl Input {
    fn anchor(&self, position: Point, cx: &EventCx<'_>) -> [f64; 2] {
        let [w, h] = self.picture_size(cx.rect());
        let center = cx.rect().center();
        [(position.x - center.x) / w, (position.y - center.y) / h]
    }

    pub(super) fn pinch(
        &mut self,
        position: Option<Point>,
        delta: f64,
        phase: GesturePhase,
        cx: &EventCx<'_>,
    ) -> EventResult {
        if self.dimensions.is_none()
            || self.press.is_some()
            || self.crop_drag.is_some()
            || !delta.is_finite()
            || phase == GesturePhase::Cancelled
        {
            self.pinch = None;
            return EventResult::IGNORED;
        }
        if phase == GesturePhase::Started {
            self.pinch = None;
        }
        // Preserve sub-percent movements even when several updates arrive before
        // the worker has published the first zoomed frame.
        let previous = self.pinch.unwrap_or(f64::from(self.zoom_percent));
        let next = (previous * (1. + delta)).clamp(100., f64::from(crate::playback::Zoom::MAX));
        self.pinch = (phase != GesturePhase::Ended).then_some(next);
        if previous.round() == next.round() {
            return EventResult::HANDLED;
        }
        self.click = None;
        self.scroll.cancel();
        let anchor = position
            .or(self.last_pointer)
            .map_or([0.; 2], |p| self.anchor(p, cx));
        self.navigation = Some(Navigation {
            target: Some(next.round() as u16),
            anchor,
            ..Default::default()
        });
        EventResult::REBUILD
    }

    pub(super) fn wheel(&mut self, ev: &WheelEvent, cx: &EventCx<'_>) -> EventResult {
        let now = cx.now();
        let scroll = &mut self.scroll;
        let precise = ev.delta_mode == WheelDeltaMode::Pixel;
        if ev.phase == GesturePhase::Cancelled {
            scroll.cancel();
            return EventResult::REBUILD;
        }
        let end = ev.phase == GesturePhase::Ended;
        if ev.delta_x == 0. && ev.delta_y == 0. {
            if end {
                scroll.horizontal = None;
                scroll.volume = 0.;
                scroll.zoom = 0.;
                if let Some((_, deadline)) = &mut scroll.seek {
                    *deadline = now;
                    return EventResult::REBUILD;
                }
            }
            return EventResult::IGNORED;
        }

        let sideways = ev.delta_x.abs() > ev.delta_y.abs();
        // Lock the dominant axis for a continuous swipe. Ordinary mouse
        // notches can change direction or modifiers with every event.
        let horizontal = match scroll.horizontal {
            Some((axis, until)) if precise && now < until && ev.phase != GesturePhase::Started => {
                axis
            }
            _ => sideways,
        };
        scroll.horizontal = (precise && !end).then_some((horizontal, now + QUIET));

        let action = if ev.modifiers.primary_shortcut() {
            WheelAction::Zoom
        } else if ev.modifiers.contains(Modifiers::SHIFT) {
            WheelAction::Seek
        } else if horizontal {
            self.config.horizontal
        } else {
            self.config.vertical
        };
        let amount = if horizontal { ev.delta_x } else { -ev.delta_y };
        if action != WheelAction::Volume {
            scroll.volume = 0.;
        }
        if action != WheelAction::Zoom {
            scroll.zoom = 0.;
        }
        match action {
            WheelAction::Volume => {
                scroll.volume += amount;
                if scroll.volume.abs() >= WHEEL_LINE_DELTA {
                    EventResult::REBUILD
                } else {
                    EventResult::HANDLED
                }
            }
            WheelAction::Zoom if self.dimensions.is_some() => {
                scroll.cancel_seek();
                scroll.zoom += amount;
                let steps = (scroll.zoom / WHEEL_LINE_DELTA).trunc() as i32;
                scroll.zoom %= WHEEL_LINE_DELTA;
                if steps == 0 {
                    return EventResult::HANDLED;
                }
                let anchor = self.anchor(ev.position, cx);
                let delta = self.navigation.get_or_insert_default();
                delta.anchor = anchor;
                delta.steps = delta.steps.saturating_add(steps);
                EventResult::REBUILD
            }
            WheelAction::Seek => {
                let Some(timeline) = self.timeline else {
                    return EventResult::IGNORED;
                };
                let current = scroll.seek.map_or(timeline.position, |s| s.0);
                let seconds = current.as_secs_f64()
                    + amount / WHEEL_LINE_DELTA * f64::from(timeline.interval);
                let target =
                    Duration::from_secs_f64(seconds.clamp(0., timeline.duration.as_secs_f64()));
                scroll.seek = Some((target, if end { now } else { now + QUIET }));
                EventResult::REBUILD
            }

            WheelAction::Off | WheelAction::Zoom => EventResult::IGNORED,
        }
    }
}
