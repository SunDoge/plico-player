//! libass stays on the subtitle decoder thread. Only owned, tightly cropped
//! image runs cross into the retained UI, in libass compositing order.
use plico::Bitmap;
use std::{ffi::CStr, ptr, sync::Arc, time::Duration};

#[allow(dead_code, non_camel_case_types, non_upper_case_globals, clippy::all)]
#[rustfmt::skip]
mod sys;
mod plain;
pub(crate) use plain::Plain;
use sys::*;

use crate::subtitles::{Layer, Run, Style};

pub(crate) struct Renderer {
    library: *mut ASS_Library,
    renderer: *mut ASS_Renderer,
    track: *mut ASS_Track,
    limited: bool,
    configuration: Option<([u32; 2], Style)>,
    layer: Option<Arc<Layer>>,
}

impl Drop for Renderer {
    fn drop(&mut self) {
        // SAFETY: Each non-null handle is owned here, including on partial init.
        unsafe {
            if !self.track.is_null() {
                ass_free_track(self.track);
            }
            if !self.renderer.is_null() {
                ass_renderer_done(self.renderer);
            }
            if !self.library.is_null() {
                ass_library_done(self.library);
            }
        }
    }
}

impl Renderer {
    pub fn new<'a>(
        header: &[u8],
        fonts: impl Iterator<Item = std::borrow::Cow<'a, [u8]>>,
    ) -> Result<Self, String> {
        // SAFETY: libass copies the header and font data during these calls.
        unsafe {
            let mut this = Self {
                library: ass_library_init(),
                renderer: ptr::null_mut(),
                track: ptr::null_mut(),
                limited: false,
                configuration: None,
                layer: None,
            };
            if this.library.is_null() {
                return Err("Cannot initialize libass".into());
            }
            for (i, font) in fonts.enumerate() {
                let name = std::ffi::CString::new(format!("embedded-{i}.ttf")).unwrap();
                ass_add_font(
                    this.library,
                    name.as_ptr(),
                    font.as_ptr().cast(),
                    font.len() as i32,
                );
            }
            this.renderer = ass_renderer_init(this.library);
            this.track = ass_new_track(this.library);
            if this.renderer.is_null() || this.track.is_null() {
                return Err("Cannot create ASS subtitle renderer".into());
            }
            ass_set_cache_limits(this.renderer, 4096, 32);
            ass_set_fonts(
                this.renderer,
                ptr::null(),
                c"sans-serif".as_ptr(),
                1,
                ptr::null(),
                1,
            );
            ass_process_codec_private(this.track, header.as_ptr().cast(), header.len() as i32);
            ass_configure_prune(this.track, 1000);
            Ok(this)
        }
    }

    pub fn push(&mut self, event: &CStr, start: Duration, duration: Duration) {
        // SAFETY: FFmpeg owns the string until subtitle_free. libass parses it now.
        unsafe {
            ass_process_chunk(
                self.track,
                event.as_ptr(),
                event.to_bytes().len() as i32,
                start.as_millis() as i64,
                duration.as_millis() as i64,
            );
        }
    }

    pub fn clear(&mut self) {
        // SAFETY: The worker owns the track and no render is in progress.
        unsafe { ass_flush_events(self.track) };
        self.layer = None;
    }

    pub fn render(
        &mut self,
        at: Duration,
        size: [u32; 2],
        style: Style,
    ) -> Result<Arc<Layer>, String> {
        if self.configuration != Some((size, style)) {
            self.limited = false;
        }
        self.render_frame(at, size, style)
    }

    fn render_frame(
        &mut self,
        at: Duration,
        size: [u32; 2],
        style: Style,
    ) -> Result<Arc<Layer>, String> {
        let edge = size[0].max(size[1]).max(1);
        let target = if self.limited {
            1920
        } else {
            edge.clamp(1920, 3840)
        };
        let scale = f64::from(target) / f64::from(edge);
        let canvas = size.map(|v| (f64::from(v) * scale).round().max(1.) as u32);
        let mut changed = 0;
        // SAFETY: All pointers remain valid until the next libass call. Never
        // expose a borrowed bitmap to the UI or retain it across frames.
        unsafe {
            if self.configuration != Some((size, style)) {
                let [w, h] = size.map(|v| v as i32);
                let [rw, rh] = canvas.map(|v| v as i32);
                ass_set_frame_size(self.renderer, rw, rh);
                ass_set_storage_size(self.renderer, w, h);
                ass_set_font_scale(self.renderer, f64::from(style.scale) / 100.);
                ass_set_line_position(self.renderer, f64::from(style.lift));
                self.configuration = Some((size, style));
                self.layer = None;
            }
            let mut head = ass_render_frame(
                self.renderer,
                self.track,
                at.as_millis() as i64,
                &mut changed,
            );
            if changed == 0
                && let Some(layer) = &self.layer
            {
                return Ok(layer.clone());
            }
            let mut runs = Vec::new();
            let mut remaining = 8_388_608_usize;
            while let Some(mask) = head.as_ref() {
                head = mask.next;
                if mask.w <= 0 || mask.h <= 0 || mask.bitmap.is_null() {
                    continue;
                }
                let (w, h) = (mask.w as usize, mask.h as usize);
                if mask.stride < mask.w || w > target as usize || h > target as usize {
                    return Err("Invalid subtitle image dimensions".into());
                }
                if w * h > remaining || runs.len() >= 2048 {
                    // Dense drawings can fit at HD but exceed the per-layer
                    // budget at UHD. Retry once and keep that resolution until
                    // the video geometry or style changes to avoid oscillation.
                    if target > 1920 {
                        drop(runs);
                        self.limited = true;
                        self.configuration = None;
                        return self.render_frame(at, size, style);
                    }
                    return Err("Subtitle image exceeds rendering budget".into());
                }
                remaining -= w * h;
                // libass reports 1 when only positions changed. Preserve
                // Plico's blob identity to avoid uploading moving text again.
                if changed == 1
                    && let Some(previous) = self
                        .layer
                        .as_ref()
                        .and_then(|layer| layer.runs.get(runs.len()))
                    && previous.bitmap.dimensions() == [w as u32, h as u32]
                {
                    runs.push(Run {
                        offset: [mask.dst_x, mask.dst_y],
                        bitmap: previous.bitmap.clone(),
                    });
                    continue;
                }
                let [r, g, b, transparency] = mask.color.to_be_bytes();
                let opacity = 255 - u16::from(transparency);
                let mut rgba = Vec::with_capacity(w * h * 4);
                for y in 0..h {
                    // The final row has no guaranteed stride padding.
                    let row =
                        std::slice::from_raw_parts(mask.bitmap.add(y * mask.stride as usize), w);
                    for &coverage in row {
                        let a = ((u16::from(coverage) * opacity + 127) / 255) as u8;
                        rgba.extend_from_slice(&[r, g, b, a]);
                    }
                }
                runs.push(Run {
                    offset: [mask.dst_x, mask.dst_y],
                    bitmap: Bitmap::from_rgba(w as u32, h as u32, rgba)
                        .map_err(|e| e.to_string())?,
                });
            }
            let layer = Arc::new(Layer {
                size: canvas,
                runs,
                bitmap_layout: false,
            });
            self.layer = Some(layer.clone());
            Ok(layer)
        }
    }
}

#[cfg(test)]
mod tests;
