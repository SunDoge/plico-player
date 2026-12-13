//! CPU compositing only runs on the frame export thread. The snapshot retains
//! visible runs, never a decoder, GPU texture, or playback session.
use super::*;
use crate::subtitles::Style;
use plico::drawing::{Affine, Rect};

use tiny_skia::{FilterQuality, Pixmap, PixmapMut, PixmapPaint, Transform};

pub(super) struct Caption(styled::Overlay);

impl Caption {
    pub(super) fn snapshot(
        state: &crate::subtitles::Subtitle,
        style: Style,
        lane: Lane,
    ) -> Option<Self> {
        let layer = state.styled.as_ref()?;
        (!layer.runs.is_empty()).then(|| {
            Self(styled::Overlay {
                layer: layer.clone(),
                style,
                lane,
                reserve_controls: false,
            })
        })
    }

    pub(super) fn composite(captions: [Option<Self>; 2], image: Bitmap) -> Result<Bitmap, String> {
        let [width, height] = image.dimensions();
        if captions.iter().all(Option::is_none) {
            return Ok(image);
        }
        let mut rgba = image.pixels().to_vec();
        let opaque = rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 255);
        if !opaque {
            premultiply(&mut rgba);
        }
        let mut target =
            PixmapMut::from_bytes(&mut rgba, width, height).ok_or("Invalid video dimensions")?;
        let paint = PixmapPaint {
            quality: FilterQuality::Bilinear,
            ..Default::default()
        };
        for Self(overlay) in captions.into_iter().flatten() {
            let bounds = Rect::new(0., 0., width.into(), height.into());
            let Some(transform) = overlay.transform(bounds) else {
                continue;
            };
            for run in &overlay.layer.runs {
                let [w, h] = run.bitmap.dimensions();
                let mut source = Pixmap::new(w, h).ok_or("Invalid subtitle dimensions")?;
                source.data_mut().copy_from_slice(run.bitmap.pixels());
                premultiply(source.data_mut());
                let [x, y] = run.offset.map(f64::from);
                let [a, b, c, d, e, f] = (transform * Affine::translate((x, y)))
                    .as_coeffs()
                    .map(|n| n as f32);
                target.draw_pixmap(
                    0,
                    0,
                    source.as_ref(),
                    &paint,
                    Transform::from_row(a, b, c, d, e, f),
                    None,
                );
            }
        }
        if !opaque {
            for px in rgba.as_chunks_mut::<4>().0 {
                let alpha = u32::from(px[3]);
                if alpha == 0 || alpha == 255 {
                    continue;
                }
                for channel in &mut px[..3] {
                    *channel = ((u32::from(*channel) * 255 + alpha / 2) / alpha).min(255) as u8;
                }
            }
        }
        Bitmap::from_rgba(width, height, rgba).map_err(|e| e.to_string())
    }
}

fn premultiply(bytes: &mut [u8]) {
    for pixel in bytes.as_chunks_mut::<4>().0 {
        let alpha = u16::from(pixel[3]);
        for channel in &mut pixel[..3] {
            *channel = ((u16::from(*channel) * alpha + 127) / 255) as u8;
        }
    }
}
