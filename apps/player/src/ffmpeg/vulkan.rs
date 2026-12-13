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
        index: i32,
        renderer: *mut c_void,
        params: *const c_void,
        codecs: ash::vk::VideoCodecOperationFlagsKHR,
    ) -> Result<Self, String> {
        use ash::vk::VideoCodecOperationFlagsKHR as Ops;
        Self::input(path)?
            .decode_with(AVMEDIA_TYPE_VIDEO, index, true, |codec| unsafe {
                let op = match (*codec).codec_id {
                    AV_CODEC_ID_H264 => Ops::DECODE_H264,
                    AV_CODEC_ID_HEVC => Ops::DECODE_H265,
                    AV_CODEC_ID_AV1 => Ops::DECODE_AV1,
                    _ => return Err("codec not supported by the Vulkan decoder".into()),
                };
                if !codecs.contains(op) {
                    return Err("video queue does not support this codec".into());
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
