use std::time::Duration;

// Media time = cue time × scale + delay. Fixed point avoids accumulating
// rounding error across seeks, playback speed changes and long episodes.
const ONE: u128 = 1_000_000_000;
const LIMIT_MS: i32 = 60_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Timing {
    pub delay_ms: i32,
    scale: u32,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Mark {
    pub cue: Duration,
    pub media: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            delay_ms: 0,
            scale: ONE as u32,
        }
    }
}

fn duration(ns: u128) -> Duration {
    if ns >= Duration::MAX.as_nanos() {
        Duration::MAX
    } else {
        Duration::new((ns / ONE) as u64, (ns % ONE) as u32)
    }
}

impl Timing {
    pub fn valid(self) -> bool {
        (-LIMIT_MS..=LIMIT_MS).contains(&self.delay_ms)
            && (ONE / 2..=ONE * 2).contains(&u128::from(self.scale))
    }

    pub fn percentage(self) -> f64 {
        self.scale as f64 * 100. / ONE as f64
    }

    pub fn adjusted(self, delta: Option<i32>) -> Self {
        let delay_ms = delta.map_or(0, |ms| {
            self.delay_ms.saturating_add(ms).clamp(-LIMIT_MS, LIMIT_MS)
        });
        Self { delay_ms, ..self }
    }

    fn scaled(self, cue: Duration) -> Duration {
        if self.scale == ONE as u32 {
            return cue;
        }
        duration((cue.as_nanos() * u128::from(self.scale)).div_ceil(ONE))
    }

    pub fn media(self, cue: Duration) -> Duration {
        let time = self.scaled(cue);
        let delta = Duration::from_millis(self.delay_ms.unsigned_abs().into());
        if self.delay_ms < 0 {
            time.saturating_sub(delta)
        } else {
            time.saturating_add(delta)
        }
    }

    pub fn cue(self, media: Duration) -> Option<Duration> {
        let delta = Duration::from_millis(self.delay_ms.unsigned_abs().into());
        let time = if self.delay_ms < 0 {
            media.saturating_add(delta)
        } else {
            media.checked_sub(delta)?
        };
        if self.scale == ONE as u32 {
            return Some(time);
        }
        Some(duration(time.as_nanos() * ONE / u128::from(self.scale)))
    }

    pub fn align(self, mark: Mark) -> Option<Self> {
        // Round the offset down so that the selected cue is already visible.
        let ns = mark.media.as_nanos() as i128 - self.scaled(mark.cue).as_nanos() as i128;
        let delay_ms = i32::try_from(ns.div_euclid(1_000_000)).ok()?;
        (-LIMIT_MS..=LIMIT_MS)
            .contains(&delay_ms)
            .then_some(Self { delay_ms, ..self })
    }

    pub fn fit(a: Mark, b: Mark) -> Option<Self> {
        let (first, last) = if a.cue < b.cue { (a, b) } else { (b, a) };
        let cues = last.cue - first.cue;
        if cues < Duration::from_secs(1) {
            return None;
        }
        let elapsed = last.media.checked_sub(first.media)?;
        let scale = elapsed.as_nanos() * ONE / cues.as_nanos();
        if !(ONE / 2..=ONE * 2).contains(&scale) {
            return None;
        }
        Self {
            scale: scale as u32,
            delay_ms: 0,
        }
        .align(first)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn mark(cue: u64, media: u64) -> Mark {
        Mark {
            cue: Duration::from_millis(cue),
            media: Duration::from_millis(media),
        }
    }

    #[test]
    fn two_point_fit_orders_marks_and_never_seeks_before_the_cue() {
        let a = mark(10_000, 9_500);
        let b = mark(2_410_000, 2_512_000);
        let t = Timing::fit(a, b).unwrap();
        assert_eq!(Some(t), Timing::fit(b, a));
        for point in [a, b] {
            let start = t.media(point.cue);
            assert!(start <= point.media && point.media - start < Duration::from_millis(1));
        }
        for ms in [10_000, 125_134, 2_410_000, 32_400_000] {
            let cue = Duration::from_millis(ms);
            let start = t.media(cue);
            assert!(t.cue(start).unwrap() >= cue);
            assert!(t.cue(start - Duration::from_nanos(1)).unwrap() < cue);
        }
        assert!(Timing::fit(a, a).is_none());
        assert!(Timing::fit(a, mark(12_000, 9000)).is_none());
        assert!(Timing::fit(a, mark(12_000, 40_000)).is_none());
        assert_eq!(t.adjusted(None).percentage(), t.percentage());
        assert_eq!(t.adjusted(None).delay_ms, 0);
    }
}
