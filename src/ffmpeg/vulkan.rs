use super::{Decoder, check, sys::*};
use std::ffi::{CStr, c_void};

unsafe extern "C" {
    fn video_device_features(
        renderer: *mut c_void,
        device: *mut AVBufferRef,
        params: *const c_void,
    );
}

// SAFETY: FFmpeg supplies a sentinel-terminated list during codec negotiation.
unsafe extern "C" fn choose_format(
    _: *mut AVCodecContext,
    mut format: *const AVPixelFormat,
) -> AVPixelFormat {
    unsafe {
        while !matches!(*format, AV_PIX_FMT_NONE | AV_PIX_FMT_VULKAN) {
            format = format.add(1);
        }
        *format
    }
}

impl Decoder {
    /// The renderer's Vulkan device, feature chain and extension lists must
    /// outlive the decoder. Params is borrowed only for the import.
    pub(crate) unsafe fn vulkan(
        path: &CStr,
        renderer: *mut c_void,
        params: *const c_void,
    ) -> Result<Self, String> {
        Self::open(path, AVMEDIA_TYPE_VIDEO, |codec| unsafe {
            if (*codec).codec_id != AV_CODEC_ID_H264 {
                return Err("Vulkan decode requires H.264".into());
            }
            let device = av_hwdevice_ctx_alloc(AV_HWDEVICE_TYPE_VULKAN);
            if device.is_null() {
                return Err("Cannot allocate Vulkan device context".into());
            }
            // Transfer ownership immediately so avcodec_free_context covers errors too.
            (*codec).hw_device_ctx = device;
            video_device_features(renderer, device, params);
            check(av_hwdevice_ctx_init(device))?;
            (*codec).thread_count = 1;
            (*codec).get_format = Some(choose_format);
            Ok(())
        })?
        .ok_or_else(|| "No video track".into())
    }
}
