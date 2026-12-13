//! Decode frames are mapped and rendered with the player's libplacebo bindings.

use std::{ffi::c_void, mem::MaybeUninit};

#[allow(dead_code, non_camel_case_types, non_upper_case_globals, clippy::all)]
#[rustfmt::skip]
mod sys;

pub(crate) use sys::pl_color_adjustment as Adjustment;

impl crate::playback::ColorControls {
    pub(crate) fn adjustment(self) -> Adjustment {
        let fraction = |v: i16| f32::from(v) / 100.;
        Adjustment {
            brightness: fraction(self.brightness),
            contrast: 1. + fraction(self.contrast),
            saturation: 1. + fraction(self.saturation),
            hue: f32::from(self.hue).to_radians(),
            gamma: 1. + fraction(self.gamma),
            temperature: fraction(self.temperature),
        }
    }
}

use sys::{
    pl_avframe_params, pl_color_repr_rgb, pl_color_space_srgb, pl_frame, pl_gpu, pl_map_avframe_ex,
    pl_plane, pl_render_image, pl_renderer, pl_tex, pl_unmap_avframe,
};

#[cfg(target_os = "linux")]
unsafe extern "C" {
    fn video_check_direct_input(gpu: pl_gpu, mapped: *const pl_frame, frame: *const c_void)
    -> bool;
}

unsafe extern "C" {
    fn video_render_hdr(
        renderer: pl_renderer,
        source: *const pl_frame,
        output: *const pl_frame,
        params: *const sys::pl_render_params,
        curve: u8,
    ) -> bool;
}

pub(crate) fn interlaced(decoder: &crate::ffmpeg::Decoder) -> bool {
    // SAFETY: Only the decoder owns this frame and the query does not retain it.
    unsafe { sys::pl_field_from_avframe(decoder.raw_frame()) != sys::pl_field_PL_FIELD_NONE }
}

// SAFETY: The C video backend keeps all handles and the AVFrame alive for this
// call. backing points to four reusable textures on this GPU. Only the video
// owner calls this function, so libplacebo renderer and GPU access are exclusive.
#[unsafe(no_mangle)]
unsafe extern "C" fn plico_player_draw_frame(
    gpu: pl_gpu,
    renderer: pl_renderer,
    target: pl_tex,
    decoded: *const c_void,
    prev: *const pl_frame,
    next: *const pl_frame,
    backing: *mut pl_tex,
    direct: bool,
    transform: &crate::native::Transform,
    params: *const sys::pl_render_params,
) -> bool {
    let mut source = MaybeUninit::<pl_frame>::uninit();
    // SAFETY: The frame mapper and decoder share the same FFmpeg headers and ABI.
    unsafe {
        if !pl_map_avframe_ex(
            gpu,
            source.as_mut_ptr(),
            &pl_avframe_params {
                frame: decoded,
                // A null texture array forces hardware mapping in direct mode.
                tex: if direct {
                    std::ptr::null_mut()
                } else {
                    backing
                },
                map_dovi: true,
                map_dovi_force: false,
            },
        ) {
            return false;
        }

        #[cfg(target_os = "linux")]
        if direct && !video_check_direct_input(gpu, source.as_ptr(), decoded) {
            pl_unmap_avframe(gpu, source.as_mut_ptr());
            return false;
        }

        let image = source.assume_init_mut();
        // This already includes the frame or stream display matrix.
        image.rotation = transform.turns;
        // Field parity refers to the decoded scanlines before crop and rotation.
        use crate::playback::Deinterlace;
        image.field = match transform.deinterlace {
            Deinterlace::Auto => sys::pl_field_from_avframe(decoded),
            Deinterlace::Off => sys::pl_field_PL_FIELD_NONE,
            Deinterlace::Top => sys::pl_field_PL_FIELD_TOP,
            Deinterlace::Bottom => sys::pl_field_PL_FIELD_BOTTOM,
        };
        image.prev = prev;
        image.next = next;
        image.first_field = image.field;
        if transform.second_field {
            image.field = match image.first_field {
                sys::pl_field_PL_FIELD_TOP => sys::pl_field_PL_FIELD_BOTTOM,
                sys::pl_field_PL_FIELD_BOTTOM => sys::pl_field_PL_FIELD_TOP,
                _ => sys::pl_field_PL_FIELD_NONE,
            };
        }
        let crop = &mut image.crop;
        let [x, y] = transform.offset;
        let [inset_x, inset_y] = transform.inset;
        let width = crop.x1 - crop.x0;
        let height = crop.y1 - crop.y0;
        crop.x0 += width * (inset_x + x);
        crop.x1 -= width * (inset_x - x);
        crop.y0 += height * (inset_y + y);
        crop.y1 -= height * (inset_y - y);
        if transform.reverse[0] {
            std::mem::swap(&mut crop.x0, &mut crop.x1);
        }
        if transform.reverse[1] {
            std::mem::swap(&mut crop.y0, &mut crop.y1);
        }
        let mut output = pl_frame {
            num_planes: 1,
            repr: pl_color_repr_rgb,
            color: pl_color_space_srgb,
            ..pl_frame::default()
        };
        output.planes[0] = pl_plane {
            texture: target,
            components: 4,
            component_mapping: [0, 1, 2, 3],
            ..pl_plane::default()
        };
        // Check the mapped frame, not just the container. A stream can switch
        // transfer functions, and Dolby Vision mapping may change the input.
        let hdr = matches!(
            image.color.transfer,
            sys::pl_color_transfer_PL_COLOR_TRC_PQ | sys::pl_color_transfer_PL_COLOR_TRC_HLG
        );
        let rendered = if hdr && transform.tone_map != crate::playback::ToneMap::Auto {
            video_render_hdr(
                renderer,
                source.as_ptr(),
                &output,
                params,
                transform.tone_map as u8,
            )
        } else {
            pl_render_image(renderer, source.as_ptr(), &output, params)
        };
        pl_unmap_avframe(gpu, source.as_mut_ptr());
        rendered
    }
}

#[cfg(target_os = "linux")]
pub(crate) struct ShaderCache(sys::pl_cache);

#[cfg(target_os = "linux")]
impl Default for ShaderCache {
    fn default() -> Self {
        let params = sys::pl_cache_params {
            max_total_size: 16 * 1024 * 1024,
            ..Default::default()
        };
        // SAFETY: libplacebo copies the parameters, with no log or callbacks.
        Self(unsafe { sys::pl_cache_create(&params) })
    }
}

#[cfg(target_os = "linux")]
impl ShaderCache {
    pub(crate) fn raw(&self) -> *const c_void {
        self.0.cast()
    }

    #[cfg(test)]
    pub(crate) fn bytes(&self) -> usize {
        // SAFETY: The borrowed cache remains live throughout the query.
        unsafe { sys::pl_cache_size(self.0) }
    }
}

#[cfg(target_os = "linux")]
impl Drop for ShaderCache {
    fn drop(&mut self) {
        // SAFETY: Renderers retain the owner until their GPU is destroyed.
        unsafe { sys::pl_cache_destroy(&mut self.0) }
    }
}
