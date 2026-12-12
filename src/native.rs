use crate::ffmpeg::Decoder;
use std::ffi::{CStr, c_char, c_int, c_void};
use std::ptr::NonNull;
use std::time::Duration;

use plico::Bitmap;

pub(crate) const ERROR_CAPACITY: usize = 256;
pub(crate) type ErrorBuffer = [c_char; ERROR_CAPACITY];

#[derive(Default)]
pub(crate) struct VideoFrame {
    pub(crate) pts: i64,
    pub(crate) end: i64,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) aspect: f64,
}

impl VideoFrame {
    pub(crate) fn position(&self) -> Duration {
        Duration::from_micros(self.pts.max(0) as u64)
    }

    pub(crate) fn output_size(&self) -> [u32; 2] {
        let width = (f64::from(self.width) * self.aspect).max(1.);
        let height = f64::from(self.height);
        let scale = (4096. / width.max(height)).min(1.);
        let width = (width * scale).round().max(1.) as u32;
        let height = (height * scale).round().max(1.) as u32;
        [width, height]
    }

    pub(crate) fn ends_at(&self) -> Duration {
        Duration::from_micros(self.end.max(0) as u64)
    }
}

unsafe extern "C" {
    fn video_open(error: *mut c_char) -> *mut c_void;
    fn video_close(video: *mut c_void);
    fn video_render(
        video: *mut c_void,
        frame: *const c_void,
        pixels: *mut u8,
        width: u32,
        height: u32,
        error: *mut c_char,
    ) -> c_int;
}

pub(crate) fn error_text(error: &ErrorBuffer) -> String {
    // SAFETY: The buffer starts zeroed and native writes use snprintf with its capacity.
    unsafe { CStr::from_ptr(error.as_ptr()) }
        .to_string_lossy()
        .into_owned()
}

pub(crate) struct Video {
    renderer: NonNull<c_void>,
    decoder: Decoder,
}

impl Video {
    pub(crate) fn open(path: &CStr) -> Result<Self, String> {
        let decoder = Decoder::video(path)?;
        let mut error = [0; ERROR_CAPACITY];
        // SAFETY: The diagnostic buffer outlives the call.
        let renderer = NonNull::new(unsafe { video_open(error.as_mut_ptr()) })
            .ok_or_else(|| error_text(&error))?;
        Ok(Self { renderer, decoder })
    }

    pub(crate) fn duration(&self) -> Option<Duration> {
        self.decoder.duration()
    }
    pub(crate) fn seekable(&self) -> bool {
        self.decoder.seekable()
    }
    pub(crate) fn seek(&mut self, at: Duration) -> Result<(), String> {
        self.decoder.seek(at)
    }
    pub(crate) fn next(&mut self) -> Result<Option<VideoFrame>, String> {
        self.decoder.next()
    }

    pub(crate) fn render(&mut self, frame: &VideoFrame) -> Result<Bitmap, String> {
        let [width, height] = frame.output_size();
        let mut pixels = vec![0; width as usize * height as usize * 4];
        let mut error = [0; ERROR_CAPACITY];
        // SAFETY: The output allocation covers width * height tightly packed RGBA pixels.
        let code = unsafe {
            video_render(
                self.renderer.as_ptr(),
                self.decoder.raw_frame(),
                pixels.as_mut_ptr(),
                width,
                height,
                error.as_mut_ptr(),
            )
        };
        if code < 0 {
            return Err(error_text(&error));
        }
        Bitmap::from_rgba(width, height, pixels).map_err(|error| error.to_string())
    }
}

impl Drop for Video {
    fn drop(&mut self) {
        // SAFETY: This is the sole owner of the native handle.
        unsafe { video_close(self.renderer.as_ptr()) }
    }
}

#[test]
#[ignore = "needs libplacebo Vulkan and the alternating PLICO_TEST_VIDEO clip"]
fn software_decode_and_rewind() {
    let path = std::ffi::CString::new(std::env::var("PLICO_TEST_VIDEO").unwrap()).unwrap();
    assert!(Decoder::audio(&path).unwrap().is_none());
    let mut video = Video::open(&path).unwrap();
    for i in 0..30 {
        let frame = video.next().unwrap().unwrap();
        assert!(frame.ends_at() > frame.position());
        let image = video.render(&frame).unwrap();
        let offset = image.pixels().len() / 2 + image.dimensions()[0] as usize * 2;
        let pixel = &image.pixels()[offset..offset + 4];
        assert!(
            pixel[i % 2] > 200 && pixel[1 - i % 2] < 50,
            "{i}: {pixel:?}"
        );
    }
    assert!(video.next().unwrap().is_none());
    video.seek(Duration::ZERO).unwrap();
    assert_eq!(video.next().unwrap().unwrap().position(), Duration::ZERO);
}
