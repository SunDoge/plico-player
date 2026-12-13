//! Bounds in the center-cropped image, before manual rotation and reflection.
//! Keeping the selection in picture space makes it follow subsequent edits.
use super::VideoSettings;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Selection {
    // Millionths removed from each edge, [left, top], [right, bottom].
    margins: [[u32; 2]; 2],
}

pub(crate) fn unrotate([x, y]: [f64; 2], turns: i32) -> [f64; 2] {
    match turns.rem_euclid(4) {
        1 => [y, -x],
        2 => [-x, -y],
        3 => [-y, x],
        _ => [x, y],
    }
}

impl Selection {
    const SCALE: f64 = 1_000_000.;

    pub(super) fn valid(self) -> bool {
        let [lo, hi] = self.margins;
        (0..2).all(|i| lo[i].saturating_add(hi[i]) <= 999_000)
    }

    pub fn bounds(self) -> [[f64; 2]; 2] {
        let [lo, hi] = self.margins;
        [
            lo.map(|v| f64::from(v) / Self::SCALE),
            hi.map(|v| 1. - f64::from(v) / Self::SCALE),
        ]
    }
}

impl VideoSettings {
    /// Include the visible pan and zoom, then return the new crop at fit.
    pub fn select_region(mut self, points: [[f64; 2]; 2]) -> Option<Self> {
        let [lo, hi] = self.selection.bounds();
        let center = self.zoom.center();
        let scale = 100. / f64::from(self.zoom.percent());
        let [a, b] = points.map(|mut point| {
            for (i, reverse) in [self.mirror, self.flip].into_iter().enumerate() {
                let pos = center[i] + (point[i] - 0.5) * scale;
                point[i] = if reverse { -pos } else { pos };
            }
            unrotate(point, self.turns.into())
        });
        for i in 0..2 {
            let map = |v: f64| lo[i] + (hi[i] - lo[i]) * (v + 0.5).clamp(0., 1.);
            let start = map(a[i].min(b[i]));
            let end = map(a[i].max(b[i]));
            // Avoid degenerate samples on repeated crops.
            if end - start < 0.001 {
                return None;
            }
            self.selection.margins[0][i] = (start * Selection::SCALE).round() as u32;
            self.selection.margins[1][i] = ((1. - end) * Selection::SCALE).round() as u32;
        }
        self.zoom = Default::default();
        Some(self)
    }
}

#[test]
fn compose_crop_pan_zoom_and_rotation() {
    let mut settings = VideoSettings::default();
    settings.zoom = settings.zoom.resized(200, [0.5, 0.5]);
    let selected = settings.select_region([[0., 0.], [1., 1.]]).unwrap();
    assert_eq!(selected.selection.bounds(), [[0.5, 0.5], [1., 1.]]);
    assert_eq!(selected.zoom.percent(), 100);
    let rotated = VideoSettings {
        turns: 1,
        ..selected
    };
    let top_left = rotated.select_region([[0., 0.], [0.5, 0.5]]).unwrap();
    assert_eq!(top_left.selection.bounds(), [[0.5, 0.75], [0.75, 1.]]);
    assert!(top_left.select_region([[0., 0.], [0.0001, 0.1]]).is_none());
}
