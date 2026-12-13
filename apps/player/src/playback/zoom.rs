//! Positions are in final screen axes, relative to the center-cropped picture.
//! Keep them fixed point for exact settings comparisons and cache keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Zoom {
    percent: u16,
    center: [i32; 2],
}

impl Default for Zoom {
    fn default() -> Self {
        Self {
            percent: 100,
            center: [0; 2],
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Navigation {
    pub reset: bool,
    pub steps: i32,
    /// Absolute magnification for continuous pinch gestures.
    pub target: Option<u16>,
    /// Pointer relative to the middle of the displayed image, in image widths/heights.
    pub anchor: [f64; 2],
    pub drag: [f64; 2],
}

impl Zoom {
    const UNITS: f64 = 1_000_000.;
    pub const MAX: u16 = 400;

    pub(super) fn valid(self) -> bool {
        (100..=Self::MAX).contains(&self.percent) && self == self.shifted([0.; 2])
    }

    pub fn percent(self) -> u16 {
        self.percent
    }

    pub fn center(self) -> [f64; 2] {
        self.center.map(|x| f64::from(x) / Self::UNITS)
    }

    pub fn resized(self, percent: u16, anchor: [f64; 2]) -> Self {
        let percent = percent.clamp(100, Self::MAX);
        let shift = 100. / f64::from(self.percent) - 100. / f64::from(percent);
        Self { percent, ..self }.shifted(anchor.map(|x| x.clamp(-0.5, 0.5) * shift))
    }

    pub fn navigate(self, delta: Navigation) -> Self {
        if delta.reset {
            return Self::default();
        }
        let percent = (i64::from(self.percent) + i64::from(delta.steps) * 10)
            .clamp(100, i64::from(Self::MAX)) as u16;
        self.shifted(delta.drag.map(|x| -x * 100. / f64::from(self.percent)))
            .resized(delta.target.unwrap_or(percent), delta.anchor)
    }

    fn shifted(mut self, offset: [f64; 2]) -> Self {
        let limit = ((1. - 100. / f64::from(self.percent)) * Self::UNITS * 0.5).floor() as i32;
        for (coord, delta) in self.center.iter_mut().zip(offset) {
            *coord = coord
                .saturating_add((delta * Self::UNITS).round() as i32)
                .clamp(-limit, limit);
        }
        self
    }
}

#[test]
fn zoom_keeps_pointer_stationary_and_drag_cannot_expose_outside_pixels() {
    let original = Zoom::default();
    let anchor = [0.4, -0.25];
    let zoom = original.resized(200, anchor);
    assert_eq!(zoom.center(), [0.2, -0.125]);
    assert_eq!(zoom.resized(100, anchor), original);
    let panned = zoom.navigate(Navigation {
        drag: [0.1, -0.25],
        ..Default::default()
    });
    assert_eq!(panned.center(), [0.15, 0.]);
    assert_eq!(
        panned
            .navigate(Navigation {
                drag: [2., -2.],
                ..Default::default()
            })
            .center(),
        [-0.25, 0.25]
    );
    assert_eq!(panned.resized(0, anchor), original);
}
