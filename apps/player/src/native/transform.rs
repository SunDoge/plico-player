use super::VideoFrame;
use crate::playback::{Anime4k, VideoSettings};

/// The C bridge forwards this pointer unchanged to the Rust render callback.
/// Insets are fractions of the visible, unrotated source rectangle.
#[repr(C)]
pub(crate) struct Transform {
    pub size: [u32; 2],
    pub inset: [f32; 2],
    pub offset: [f32; 2],
    anime4k: Anime4k,
    pub second_field: bool,
    pub deinterlace: crate::playback::Deinterlace,
    pub tone_map: crate::playback::ToneMap,
    pub turns: i32,
    pub reverse: [bool; 2],
}

// SAFETY: video_draw supplies a live Transform and a writable size_t.
// Shader bytes are embedded once and outlive every GPU context.
#[unsafe(no_mangle)]
unsafe extern "C" fn plico_player_shader(transform: &Transform, len: &mut usize) -> *const u8 {
    let shader: &[u8] = match transform.anime4k {
        Anime4k::Off => return std::ptr::null(),
        Anime4k::Light => include_bytes!("../../shaders/anime4k/Anime4K_Upscale_CNN_x2_S.glsl"),
        Anime4k::Balanced => include_bytes!("../../shaders/anime4k/Anime4K_Upscale_CNN_x2_M.glsl"),
        Anime4k::Quality => include_bytes!("../../shaders/anime4k/Anime4K_Upscale_CNN_x2_L.glsl"),
    };
    *len = shader.len();
    shader.as_ptr()
}

#[cfg(target_os = "linux")]
impl Transform {
    /// Keep libplacebo scaling for crop, anamorphic video and capped output.
    pub(crate) fn split_cnn(&mut self, mut input: [u32; 2]) -> bool {
        if self.turns % 2 != 0 {
            input.swap(0, 1);
        }
        if self.anime4k == Anime4k::Off
            || self.inset != [0.; 2]
            || self.size != input.map(|n| n.saturating_mul(2))
        {
            return false;
        }
        self.size = input;
        self.anime4k = Anime4k::Off;
        true
    }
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
        // Use a stable texture size while resizing the window. The upstream
        // CNN skips a pass unless both axes exceed 1.2x the input.
        let limit = 4096. / w.max(h);
        let (scale, anime4k) = if settings.anime4k != Anime4k::Off && limit > 1.2 {
            (limit.min(2.), settings.anime4k)
        } else {
            (limit.min(1.), Anime4k::Off)
        };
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
            anime4k,
            second_field: self.phase == super::Phase::Second,
            deinterlace: settings.deinterlace,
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

#[test]
fn upscaling_preserves_rotation_and_respects_the_texture_limit() {
    let settings = VideoSettings {
        anime4k: Anime4k::Light,
        ..Default::default()
    };
    for (width, height, expected, enabled) in [
        (1920, 1080, [2160, 3840], true),
        (2560, 1440, [2304, 4096], true),
        (3840, 2160, [2160, 3840], false),
        (7680, 4320, [2304, 4096], false),
    ] {
        let transform = VideoFrame {
            width,
            height,
            aspect: 1.,
            orientation: 1,
            ..Default::default()
        }
        .transform(settings);
        assert_eq!(transform.size, expected);
        assert_eq!(transform.anime4k != Anime4k::Off, enabled);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn compute_requires_uncropped_native_double_size_and_enabled_model() {
    let frame = VideoFrame {
        width: 1920,
        height: 1080,
        aspect: 1.,
        ..Default::default()
    };
    let mut settings = VideoSettings {
        anime4k: Anime4k::Light,
        turns: 1,
        ..Default::default()
    };
    let mut transform = frame.transform(settings);
    assert!(transform.split_cnn([1920, 1080]));
    assert_eq!(transform.size, [1080, 1920]);
    assert!(transform.anime4k == Anime4k::Off);
    assert!(!frame.transform(settings).split_cnn([2560, 1440]));
    settings.crop = crate::playback::Aspect::Square;
    assert!(!frame.transform(settings).split_cnn([1920, 1080]));
    settings.crop = crate::playback::Aspect::Original;
    for model in [Anime4k::Balanced, Anime4k::Quality, Anime4k::Off] {
        settings.anime4k = model;
        assert_eq!(
            frame.transform(settings).split_cnn([1920, 1080]),
            model != Anime4k::Off
        );
    }
}
