//! Decode frames are mapped and rendered through ffcine's libplacebo bindings.

use std::{ffi::c_void, mem::MaybeUninit};

use ffcine_libplacebo_sys::{
    libav::{pl_avframe_params, pl_map_avframe_ex, pl_unmap_avframe},
    pl_color_repr_rgb, pl_color_space_srgb, pl_frame, pl_gpu, pl_plane, pl_render_default_params,
    pl_render_image, pl_renderer, pl_tex,
};

#[cfg(target_os = "linux")]
unsafe extern "C" {
    fn video_check_direct_input(gpu: pl_gpu, mapped: *const pl_frame, frame: *const c_void)
    -> bool;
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
    backing: *mut pl_tex,
    direct: bool,
) -> bool {
    let mut source = MaybeUninit::<pl_frame>::uninit();
    // SAFETY: FFmpeg and the ffcine helper were built against the same libav ABI.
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
        let rendered = pl_render_image(
            renderer,
            source.as_ptr(),
            &output,
            &raw const pl_render_default_params,
        );
        pl_unmap_avframe(gpu, source.as_mut_ptr());
        rendered
    }
}
