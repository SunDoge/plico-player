use super::VideoFrame;
use crate::playback::VideoSettings;

/// The C bridge forwards this pointer unchanged to the Rust render callback.
/// Insets are fractions of the visible, unrotated source rectangle.
#[repr(C)]
pub(crate) struct Transform {
    pub size: [u32; 2],
    pub inset: [f32; 2],
    pub offset: [f32; 2],
    pub tone_map: crate::playback::ToneMap,
    pub turns: i32,
    pub reverse: [bool; 2],
}

impl VideoFrame {
    pub(crate) fn transform(self, settings: VideoSettings) -> Transform {
        let mut w = (f64::from(self.width) * self.aspect).max(1.);
        let mut h = f64::from(self.height).max(1.);
        let portrait = self.orientation % 2 == 1;
        if portrait {
            std::mem::swap(&mut w, &mut h);
        }
        // Correct the display aspect first. A crop then removes edges without
        // stretching the remaining pixels. Manual rotation applies last.
        if let Some(ratio) = settings.aspect.ratio() {
            w = h * ratio;
        }
        let mut inset = [0.; 2];
        if let Some(ratio) = settings.crop.ratio() {
            let width = w.min(h * ratio);
            let height = h.min(w / ratio);
            inset = [
                (0.5 * (1. - width / w)) as f32,
                (0.5 * (1. - height / h)) as f32,
            ];
            if portrait {
                inset.swap(0, 1);
            }
            w = width;
            h = height;
        }
        let [lo, hi] = settings.selection.bounds();
        let mut fraction = [hi[0] - lo[0], hi[1] - lo[1]];
        w *= fraction[0];
        h *= fraction[1];
        let crop_center = crate::playback::crop::unrotate(
            [(hi[0] + lo[0] - 1.) * 0.5, (hi[1] + lo[1] - 1.) * 0.5],
            self.orientation.into(),
        );
        if portrait {
            fraction.swap(0, 1);
        }
        if settings.turns % 2 == 1 {
            std::mem::swap(&mut w, &mut h);
        }
        let scale = (4096. / w.max(h)).min(1.);
        let turns = (i32::from(self.orientation) + i32::from(settings.turns)) % 4;
        // Mirror and flip refer to the screen axes after both rotations.
        let mut reverse = [settings.mirror, settings.flip];
        if turns % 2 == 1 {
            reverse.swap(0, 1);
        }
        // Undo display rotation and mirroring to locate the viewport in
        // unrotated source coordinates. Keep the output texture size fixed.
        let center = crate::playback::crop::unrotate(settings.zoom.center(), turns);
        let mut offset = [0.; 2];
        for axis in 0..2 {
            let available = 1. - 2. * inset[axis];
            let selected = available * fraction[axis] as f32;
            let visible = selected * 100. / f32::from(settings.zoom.percent());
            let pan = center[axis] as f32 * selected;
            inset[axis] = (1. - visible) * 0.5;
            let shift =
                crop_center[axis] as f32 * available + if reverse[axis] { -pan } else { pan };
            offset[axis] = shift.clamp(-inset[axis], inset[axis]);
        }
        Transform {
            tone_map: settings.tone_map,
            offset,
            size: [w, h].map(|v| (v * scale).round().max(1.) as u32),
            inset,
            turns,
            reverse,
        }
    }
}

#[test]
fn crop_uses_display_aspect_and_source_axes() {
    use crate::playback::Aspect;
    let mut frame = VideoFrame {
        width: 720,
        height: 576,
        aspect: 64. / 45.,
        ..Default::default()
    };
    let mut settings = VideoSettings {
        crop: Aspect::Square,
        ..Default::default()
    };
    let square = frame.transform(settings);
    assert_eq!(square.size, [576, 576]);
    assert_eq!(square.inset, [0.21875, 0.]);
    frame.orientation = 1;
    assert_eq!(frame.transform(settings).inset, square.inset);
    settings.crop = Aspect::Original;
    assert_eq!(frame.transform(settings).size, [576, 1024]);
    settings.turns = 3;
    let upright = frame.transform(settings);
    assert_eq!(upright.turns, 0);
    assert_eq!(upright.size, [1024, 576]);
    settings.aspect = Aspect::Classic;
    settings.crop = Aspect::Wide;
    assert_eq!(frame.transform(settings).inset, [0.125, 0.]);
}
