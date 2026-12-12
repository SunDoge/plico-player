mod decoder;
mod resample;
#[cfg(target_os = "linux")]
mod vulkan;

#[allow(dead_code, non_camel_case_types, non_upper_case_globals, non_snake_case, clippy::all)]
#[rustfmt::skip]
mod sys;

pub(crate) use decoder::Decoder;
pub(crate) use resample::Resampler;

fn check(code: i32) -> Result<i32, String> {
    if code >= 0 {
        return Ok(code);
    }
    let mut text = [0; 128];
    // SAFETY: av_strerror receives the full writable buffer size.
    unsafe {
        if sys::av_strerror(code, text.as_mut_ptr(), text.len()) < 0 {
            return Err(format!("FFmpeg error {code}"));
        }
        Err(std::ffi::CStr::from_ptr(text.as_ptr())
            .to_string_lossy()
            .into_owned())
    }
}
