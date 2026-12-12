use std::ffi::{CStr, c_char, c_int, c_void};
use std::ptr::NonNull;
use std::sync::Mutex;
use std::time::Duration;

use plico::Bitmap;

pub(crate) const ERROR_CAPACITY: usize = 256;
pub(crate) type ErrorBuffer = [c_char; ERROR_CAPACITY];

#[repr(C)]
#[derive(Default)]
pub(crate) struct VideoFrame {
    pts: i64,
    end: i64,
    width: u32,
    height: u32,
    aspect: f64,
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
    fn video_open(path: *const c_char, error: *mut c_char) -> *mut c_void;
    fn video_close(video: *mut c_void);
    fn video_duration(video: *const c_void) -> i64;
    fn video_seekable(video: *const c_void) -> c_int;
    fn video_seek(video: *mut c_void, position: i64, error: *mut c_char) -> c_int;
    fn video_next(video: *mut c_void, frame: *mut VideoFrame, error: *mut c_char) -> c_int;
    fn video_render(
        video: *mut c_void,
        pixels: *mut u8,
        width: u32,
        height: u32,
        error: *mut c_char,
    ) -> c_int;
    fn audio_open(path: *const c_char, error: *mut c_char) -> *mut c_void;
    fn audio_close(audio: *mut c_void);
    fn audio_play(audio: *mut c_void, playing: c_int);
    fn audio_seek(audio: *mut c_void, position: i64, error: *mut c_char) -> c_int;
    fn audio_tick(audio: *mut c_void, muted: c_int, error: *mut c_char) -> i64;
}

pub(crate) fn error_text(error: &ErrorBuffer) -> String {
    // SAFETY: The buffer starts zeroed and native writes use snprintf with its capacity.
    unsafe { CStr::from_ptr(error.as_ptr()) }
        .to_string_lossy()
        .into_owned()
}

fn micros(time: Duration) -> i64 {
    time.as_micros().min(i64::MAX as u128) as i64
}

// Handles are opened, used and destroyed on the playback worker thread.
pub(crate) struct Video(NonNull<c_void>);

#[cfg(target_os = "linux")]
impl Video {
    /// The shared native decoder must begin with a player_video and live for the call.
    pub(crate) unsafe fn with_borrowed<T>(
        handle: NonNull<c_void>,
        use_video: impl FnOnce(&mut Self) -> T,
    ) -> T {
        use_video(&mut std::mem::ManuallyDrop::new(Self(handle)))
    }
}

impl Video {
    pub(crate) fn open(path: &CStr) -> Result<Self, String> {
        let mut error = [0; ERROR_CAPACITY];
        // SAFETY: The C string and writable diagnostic buffer outlive the call.
        let video = unsafe { video_open(path.as_ptr(), error.as_mut_ptr()) };
        NonNull::new(video)
            .map(Self)
            .ok_or_else(|| error_text(&error))
    }

    pub(crate) fn duration(&self) -> Option<Duration> {
        // SAFETY: This handle is alive and owned by the worker.
        let duration = unsafe { video_duration(self.0.as_ptr()) };
        u64::try_from(duration).ok().map(Duration::from_micros)
    }

    pub(crate) fn seekable(&self) -> bool {
        // SAFETY: This handle is alive and owned by the worker.
        unsafe { video_seekable(self.0.as_ptr()) != 0 }
    }

    pub(crate) fn seek(&mut self, position: Duration) -> Result<(), String> {
        let mut error = [0; ERROR_CAPACITY];
        // SAFETY: This handle and the diagnostic buffer are exclusively borrowed.
        let code = unsafe { video_seek(self.0.as_ptr(), micros(position), error.as_mut_ptr()) };
        if code < 0 {
            Err(error_text(&error))
        } else {
            Ok(())
        }
    }

    pub(crate) fn next(&mut self) -> Result<Option<VideoFrame>, String> {
        let mut error = [0; ERROR_CAPACITY];
        let mut frame = VideoFrame::default();
        // SAFETY: All three arguments remain writable for the duration of this call.
        match unsafe { video_next(self.0.as_ptr(), &mut frame, error.as_mut_ptr()) } {
            1 => Ok(Some(frame)),
            0 => Ok(None),
            _ => Err(error_text(&error)),
        }
    }

    pub(crate) fn render(&mut self, frame: &VideoFrame) -> Result<Bitmap, String> {
        let [width, height] = frame.output_size();
        let mut pixels = vec![0; width as usize * height as usize * 4];
        let mut error = [0; ERROR_CAPACITY];
        // SAFETY: The output allocation covers width * height tightly packed RGBA pixels.
        let code = unsafe {
            video_render(
                self.0.as_ptr(),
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
        unsafe { video_close(self.0.as_ptr()) }
    }
}

// Opening a replacement file can overlap disposal of the previous session.
// Serialize SDL subsystem initialization and teardown across those workers.
static AUDIO_LIFETIME: Mutex<()> = Mutex::new(());

pub(crate) struct Audio(NonNull<c_void>);

impl Audio {
    pub(crate) fn open(path: &CStr) -> Result<Option<Self>, String> {
        let mut error = [0; ERROR_CAPACITY];
        let _guard = AUDIO_LIFETIME.lock().unwrap();
        // SAFETY: The C string and writable diagnostic buffer outlive the call.
        let audio = unsafe { audio_open(path.as_ptr(), error.as_mut_ptr()) };
        match NonNull::new(audio) {
            Some(audio) => Ok(Some(Self(audio))),
            None if error[0] == 0 => Ok(None),
            None => Err(error_text(&error)),
        }
    }

    pub(crate) fn play(&mut self, playing: bool) {
        // SAFETY: This handle is alive and owned by the worker.
        unsafe { audio_play(self.0.as_ptr(), c_int::from(playing)) }
    }

    pub(crate) fn seek(&mut self, position: Duration) -> Result<(), String> {
        let mut error = [0; ERROR_CAPACITY];
        // SAFETY: This handle and the diagnostic buffer are exclusively borrowed.
        let code = unsafe { audio_seek(self.0.as_ptr(), micros(position), error.as_mut_ptr()) };
        if code < 0 {
            Err(error_text(&error))
        } else {
            Ok(())
        }
    }

    pub(crate) fn tick(&mut self, muted: bool) -> Result<Option<Duration>, String> {
        let mut error = [0; ERROR_CAPACITY];
        // SAFETY: This handle and the diagnostic buffer are exclusively borrowed.
        let position =
            unsafe { audio_tick(self.0.as_ptr(), c_int::from(muted), error.as_mut_ptr()) };
        if error[0] != 0 {
            return Err(error_text(&error));
        }
        Ok(u64::try_from(position).ok().map(Duration::from_micros))
    }
}

impl Drop for Audio {
    fn drop(&mut self) {
        let _guard = AUDIO_LIFETIME.lock().unwrap();
        // SAFETY: This is the sole owner of the native handle.
        unsafe { audio_close(self.0.as_ptr()) }
    }
}
