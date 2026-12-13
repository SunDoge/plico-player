mod fields;
pub(crate) use fields::Phase;
mod transform;
use crate::ffmpeg::Decoder;
use std::ffi::{CStr, c_char, c_int, c_void};
use std::ptr::NonNull;
use std::sync::{Arc, Mutex};
use std::time::Duration;
pub(crate) use transform::Transform;

use plico::Bitmap;

pub(crate) const ERROR_CAPACITY: usize = 256;
pub(crate) type ErrorBuffer = [c_char; ERROR_CAPACITY];

#[derive(Default, Clone, Copy)]
pub(crate) struct VideoFrame {
    pub(crate) phase: Phase,
    pub(crate) interlaced: bool,
    pub(crate) pts: i64,
    pub(crate) end: i64,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) aspect: f64,
    pub(crate) orientation: u8,
}

unsafe extern "C" {
    fn video_device_open(shareable: *mut bool, error: *mut c_char) -> *mut c_void;
    fn video_device_failed(device: *mut c_void) -> bool;
    fn video_device_close(device: *mut c_void);
    fn video_buffered_open(device: *mut c_void) -> *mut c_void;
    fn video_reset(video: *mut c_void);
    fn video_buffered_close(video: *mut c_void);
    fn video_warm_field(
        video: *mut c_void,
        frame: *const c_void,
        transform: *const Transform,
        adjust: *const crate::placebo::Adjustment,
    );
    fn video_render(
        video: *mut c_void,
        frame: *const crate::ffmpeg::RenderFrames,
        pixels: *mut u8,
        width: u32,
        height: u32,
        transform: *const crate::native::Transform,
        adjust: *const crate::placebo::Adjustment,
        error: *mut c_char,
    ) -> c_int;
}

pub(crate) fn error_text(error: &ErrorBuffer) -> String {
    // SAFETY: The buffer starts zeroed and native writes use snprintf with its capacity.
    unsafe { CStr::from_ptr(error.as_ptr()) }
        .to_string_lossy()
        .into_owned()
}

// Per window. Workers overlap briefly on a file switch, so hold the lock
// through each synchronous render/download. Decoder state is never shared.
#[derive(Clone, Default)]
pub(crate) struct RenderContext(Arc<Mutex<Option<Renderer>>>);

struct Renderer {
    handle: NonNull<c_void>,
    device: Arc<Device>,
    source: Option<std::sync::Weak<()>>,
    warmed_fields: bool,
}

// SAFETY: each renderer and its textures are used only under the context lock.
unsafe impl Send for Renderer {}

struct Device(NonNull<c_void>);

// SAFETY: this headless device has no window-thread affinity. Only devices
// advertising thread-safe GPU calls enter the shared pool. Private devices
// have just one renderer and are never published to other contexts.
unsafe impl Send for Device {}
unsafe impl Sync for Device {}

// Serialize Vulkan loader startup and teardown without keeping a GPU alive
// after the last player closes. Imported wgpu devices never enter this pool.
static DEVICE: Mutex<std::sync::Weak<Device>> = Mutex::new(std::sync::Weak::new());

impl Device {
    fn retire_if_failed(&self) {
        // SAFETY: the reporting renderer still owns this device.
        if unsafe { video_device_failed(self.0.as_ptr()) } {
            let mut slot = DEVICE.lock().unwrap_or_else(|e| e.into_inner());
            // Another window may already have installed a replacement.
            if std::ptr::eq(slot.as_ptr(), self) {
                *slot = std::sync::Weak::new();
            }
        }
    }

    fn acquire() -> Result<Arc<Self>, String> {
        let mut startup = crate::startup::Startup::new();
        let mut slot = DEVICE.lock().unwrap_or_else(|e| e.into_inner());
        startup.mark("device_lock");
        if let Some(device) = slot.upgrade() {
            return Ok(device);
        }
        let mut error = [0; ERROR_CAPACITY];
        let mut shareable = false;
        // SAFETY: both output buffers live through this synchronous call.
        let raw = unsafe { video_device_open(&mut shareable, error.as_mut_ptr()) };
        startup.mark("device_create");
        let device = Arc::new(Self(NonNull::new(raw).ok_or_else(|| error_text(&error))?));
        if shareable {
            *slot = Arc::downgrade(&device);
        }
        Ok(device)
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        let _guard = DEVICE.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: the last renderer has already released its own resources.
        unsafe { video_device_close(self.0.as_ptr()) }
    }
}

impl Renderer {
    fn create() -> Result<Self, String> {
        let device = Device::acquire()?;
        // SAFETY: the renderer retains the device through video_buffered_close.
        let handle = unsafe { video_buffered_open(device.0.as_ptr()) };
        Ok(Self {
            handle: NonNull::new(handle).ok_or("Could not create the libplacebo video renderer")?,
            device,
            source: None,
            warmed_fields: false,
        })
    }
}

pub(crate) struct Video {
    context: RenderContext,
    decoder: Decoder,
    source: Arc<()>,
}

impl Video {
    #[cfg(test)]
    pub(crate) fn open(path: &CStr) -> Result<Self, String> {
        Self::with_context(path, RenderContext::default())
    }

    #[cfg(test)]
    pub(crate) fn with_context(path: &CStr, context: RenderContext) -> Result<Self, String> {
        Self::track(path, -1, context)
    }

    pub(crate) fn track(path: &CStr, index: i32, context: RenderContext) -> Result<Self, String> {
        Ok(Self::from_decoder(Decoder::video(path, index)?, context))
    }

    #[cfg(any(target_os = "macos", test))]
    pub(crate) fn prefer_videotoolbox(
        path: &CStr,
        index: i32,
        context: RenderContext,
    ) -> Result<Self, String> {
        match Decoder::videotoolbox(path, index) {
            Ok(decoder) => Ok(Self::from_decoder(decoder, context)),
            Err(error) => {
                eprintln!("Plico Player: using software decode ({error})");
                Self::track(path, index, context)
            }
        }
    }

    pub(crate) fn from_decoder(decoder: Decoder, context: RenderContext) -> Self {
        Self {
            context,
            decoder,
            source: Arc::new(()),
        }
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn is_videotoolbox(&self) -> bool {
        self.decoder.is_videotoolbox()
    }

    pub(crate) fn seek(&mut self, at: Duration) -> Result<(), String> {
        self.decoder.seek(at)
    }
    pub(crate) fn holds_at(&mut self, frame: VideoFrame, target: Duration) -> Result<bool, String> {
        self.decoder.holds_at(frame, target)
    }

    pub(crate) fn previous(&mut self, at: Duration) -> Result<Option<VideoFrame>, String> {
        self.decoder.previous(at)
    }

    pub(crate) fn next(&mut self) -> Result<Option<VideoFrame>, String> {
        self.decoder.next()
    }

    pub(crate) fn render(
        &mut self,
        frame: &VideoFrame,
        geometry: crate::playback::VideoSettings,
    ) -> Result<Bitmap, String> {
        self.render_size(frame.transform(geometry), geometry)
    }

    pub(crate) fn warm_fields(&self, frame: VideoFrame, geometry: crate::playback::VideoSettings) {
        if frame.phase == Phase::Whole {
            return;
        }
        let Ok(mut slot) = self.context.0.lock() else {
            return;
        };
        let Some(renderer) = slot.as_mut() else {
            return;
        };
        if renderer.warmed_fields || !renderer.belongs_to(self) {
            return;
        }
        renderer.warmed_fields = true;
        let mut transform = frame.transform(geometry);
        for second in [false, true] {
            transform.second_field = second;
            // SAFETY: this decoder owns the displayed frame and the renderer
            // lock keeps the existing output texture alive throughout both draws.
            unsafe {
                video_warm_field(
                    renderer.handle.as_ptr(),
                    self.decoder.raw_frame(),
                    &transform,
                    &geometry.color.adjustment(),
                )
            };
        }
    }

    pub(crate) fn thumbnail(
        &mut self,
        frame: &VideoFrame,
        geometry: crate::playback::VideoSettings,
    ) -> Result<Bitmap, String> {
        let mut transform = frame.transform(crate::playback::VideoSettings {
            anime4k: Default::default(),
            ..geometry
        });
        let [w, h] = transform.size;
        let factor = (320. / w as f64).min(180. / h as f64).min(1.);
        transform.size = [w, h].map(|n| (n as f64 * factor).round().max(1.) as u32);
        self.render_size(transform, geometry)
    }

    fn render_size(
        &mut self,
        transform: Transform,
        geometry: crate::playback::VideoSettings,
    ) -> Result<Bitmap, String> {
        let [width, height] = transform.size;
        let mut pixels = vec![0; width as usize * height as usize * 4];
        let mut error = [0; ERROR_CAPACITY];
        let frames = self.decoder.render_frames(geometry)?;
        let mut slot = self
            .context
            .0
            .lock()
            .map_err(|_| "Video renderer unavailable")?;
        let renderer = match &mut *slot {
            Some(renderer) => renderer,
            None => slot.insert(Renderer::create()?),
        };
        if !renderer.belongs_to(self) {
            renderer.reset();
            renderer.source = Some(Arc::downgrade(&self.source));
        }
        // SAFETY: The output allocation covers width * height tightly packed RGBA pixels.
        let code = unsafe {
            video_render(
                renderer.handle.as_ptr(),
                &frames,
                pixels.as_mut_ptr(),
                width,
                height,
                &transform,
                &geometry.color.adjustment(),
                error.as_mut_ptr(),
            )
        };
        if code < 0 {
            renderer.device.retire_if_failed();
            *slot = None;
            return Err(error_text(&error));
        }
        drop(slot);
        Bitmap::from_rgba(width, height, pixels).map_err(|error| error.to_string())
    }
}

impl Renderer {
    fn belongs_to(&self, video: &Video) -> bool {
        self.source
            .as_ref()
            .is_some_and(|owner| owner.as_ptr() == Arc::as_ptr(&video.source))
    }

    fn reset(&mut self) {
        if self.source.take().is_some() {
            // SAFETY: the context lock excludes draws during texture release.
            unsafe { video_reset(self.handle.as_ptr()) };
        }
    }
}

impl Drop for Video {
    fn drop(&mut self) {
        // An outgoing worker may finish after its successor's first draw.
        if let Ok(mut slot) = self.context.0.lock()
            && let Some(renderer) = slot.as_mut()
            && renderer.belongs_to(self)
        {
            renderer.reset();
        }
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        // SAFETY: This is the sole owner of the native handle.
        unsafe { video_buffered_close(self.handle.as_ptr()) }
    }
}

#[test]
#[ignore = "needs libplacebo Vulkan and the alternating PLICO_TEST_VIDEO clip"]
fn software_decode_and_rewind() {
    let path = std::ffi::CString::new(std::env::var("PLICO_TEST_VIDEO").unwrap()).unwrap();
    assert!(Decoder::audio(&path).unwrap().is_none());
    check_alternating(Video::open(&path).unwrap(), false);
}

#[test]
#[ignore = "run tools/test-video.sh for VideoToolbox on macOS and fallback elsewhere"]
fn videotoolbox_decode_and_rewind() {
    let path = std::ffi::CString::new(std::env::var("PLICO_TEST_VIDEO").unwrap()).unwrap();
    let video = Video::prefer_videotoolbox(&path, -1, Default::default()).unwrap();
    check_alternating(video, cfg!(target_os = "macos"));
}

#[cfg(test)]
fn check_alternating(mut video: Video, hardware: bool) {
    for i in 0..30 {
        let frame = video.next().unwrap().unwrap();
        assert_eq!(video.decoder.is_videotoolbox(), hardware);
        assert!(frame.ends_at() > frame.position());
        let image = video.render(&frame, Default::default()).unwrap();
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
    let second = video.next().unwrap().unwrap();
    let previous = video.previous(second.position()).unwrap().unwrap();
    assert_eq!(previous.position(), Duration::ZERO);
    let geometry = crate::playback::VideoSettings {
        turns: 1,
        aspect: crate::playback::Aspect::Classic,
        ..Default::default()
    };
    let image = video.render(&previous, geometry).unwrap();
    assert_eq!(image.dimensions(), [720, 960]);
    assert!(image.pixels()[(480 * 720 + 360) * 4] > 200);
    let mut sample = |color| {
        let settings = crate::playback::VideoSettings { color, ..geometry };
        let image = video.render(&previous, settings).unwrap();
        let offset = (480 * 720 + 360) * 4;
        <[u8; 3]>::try_from(&image.pixels()[offset..offset + 3]).unwrap()
    };
    use crate::playback::ColorControls;
    let mono = ColorControls {
        saturation: -100,
        ..Default::default()
    };
    let gray = sample(mono);
    let gamma = sample(ColorControls { gamma: 80, ..mono });
    assert!(gamma[0].abs_diff(gray[0]) > 10, "{gamma:?} vs {gray:?}");
    let warm = sample(ColorControls {
        temperature: -100,
        ..mono
    });
    assert!(warm[0] > warm[2] + 5, "{warm:?}");
    assert!(
        gray[0].abs_diff(gray[1]) < 5 && gray[1].abs_diff(gray[2]) < 5,
        "{gray:?}"
    );
    assert!(
        sample(ColorControls {
            brightness: 100,
            ..Default::default()
        })[1]
            > 180
    );
    assert!(
        sample(ColorControls {
            contrast: -100,
            ..Default::default()
        })[0]
            < 30
    );
    assert!(
        sample(ColorControls {
            hue: 180,
            ..Default::default()
        })[0]
            < 80
    );
    assert!(sample(Default::default())[0] > 200);
    assert_eq!(video.next().unwrap().unwrap().position(), second.position());
}

#[cfg(test)]
pub(crate) fn verify_portrait(mut render: impl FnMut(crate::playback::VideoSettings) -> Bitmap) {
    use crate::playback::{Aspect, VideoSettings};
    let check = |image: &Bitmap, x: usize, y: usize, channel: usize| {
        let start = (y * image.dimensions()[0] as usize + x) * 4;
        let pixel = &image.pixels()[start..start + 4];
        assert!(
            pixel[channel] > 200,
            "unexpected pixel at {x},{y}: {pixel:?}"
        );
    };
    let original = render(Default::default());
    assert_eq!(original.dimensions(), [360, 640]);
    check(&original, 180, 20, 2);
    check(&original, 180, 200, 1);
    check(&original, 180, 440, 0);
    let mut settings = VideoSettings {
        crop: Aspect::Square,
        ..Default::default()
    };
    let cropped = render(settings);
    assert_eq!(cropped.dimensions(), [360, 360]);
    check(&cropped, 180, 10, 1);
    check(&cropped, 180, 350, 0);
    settings.flip = true;
    let flipped = render(settings);
    check(&flipped, 180, 10, 0);
    check(&flipped, 180, 350, 1);
    settings.flip = false;
    settings.turns = 1;
    let rotated = render(settings);
    check(&rotated, 10, 180, 0);
    check(&rotated, 350, 180, 1);
    settings.mirror = true;
    let mirrored = render(settings);
    check(&mirrored, 10, 180, 1);
    check(&mirrored, 350, 180, 0);
    // With a square center crop the top half is green and the bottom
    // half red. Magnify the screen's left/top edge after each transform.
    for (turns, mirror, flip, color) in [
        (0, false, false, 1),
        (0, false, true, 0),
        (1, false, false, 0),
        (1, true, false, 1),
        (2, false, false, 0),
        (3, false, false, 1),
    ] {
        let zoom = crate::playback::Zoom::default().resized(200, [-0.5, -0.5]);
        let zoomed = render(VideoSettings {
            turns,
            mirror,
            flip,
            zoom,
            ..settings
        });
        assert_eq!(zoomed.dimensions(), [360, 360]);
        let region = VideoSettings {
            turns,
            mirror,
            flip,
            ..settings
        }
        .select_region([[0., 0.], [0.5, 0.5]])
        .unwrap();
        let corner = render(region);
        assert_eq!(corner.dimensions(), [180, 180]);
        check(&corner, 90, 90, color);
        for (x, y) in [(10, 10), (10, 350), (350, 10), (350, 350)] {
            check(&zoomed, x, y, color);
        }
    }
    settings.mirror = false;
    settings.crop = Aspect::Original;
    let reset = render(settings);
    assert_eq!(reset.dimensions(), [640, 360]);
    check(&reset, 10, 180, 2);
}

#[test]
#[ignore = "run tools/test-video.sh for an H.264 file with a display matrix"]
fn portrait_crop() {
    let path = std::ffi::CString::new(std::env::var("PLICO_TEST_PORTRAIT").unwrap()).unwrap();
    let context = RenderContext::default();
    if let Some(file) = std::env::var_os("PLICO_TEST_VIDEO") {
        let previous = context.clone();
        std::thread::spawn(move || {
            let path = std::ffi::CString::new(file.as_encoded_bytes()).unwrap();
            let mut video = Video::with_context(&path, previous).unwrap();
            let frame = video.next().unwrap().unwrap();
            let picture = video.render(&frame, Default::default()).unwrap();
            assert_eq!(picture.dimensions(), [1280, 720]);
        })
        .join()
        .unwrap();
    }
    let mut video = Video::with_context(&path, context).unwrap();
    let frame = video.next().unwrap().unwrap();
    verify_portrait(|settings| video.render(&frame, settings).unwrap());
    let thumbnail = video
        .thumbnail(
            &frame,
            crate::playback::VideoSettings {
                crop: crate::playback::Aspect::Square,
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(thumbnail.dimensions(), [180, 180]);
    assert!(thumbnail.pixels()[(10 * 180 + 90) * 4 + 1] > 200);
}

#[cfg(test)]
mod field_tests;
#[cfg(test)]
mod hdr_tests;

#[test]
#[ignore = "needs Vulkan and the clips generated by tools/test-formats.sh"]
fn playback_format_matrix() {
    let context = RenderContext::default();
    let check = |path: &std::path::Path| -> Result<(), String> {
        let name = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
        let mut video = Video::with_context(&name, context.clone())?;
        let mut colors = [false; 2];
        while let Some(frame) = video.next()? {
            let image = video.render(&frame, Default::default())?;
            let [w, h] = image.dimensions();
            let center = ((h / 2 * w + w / 2) * 4) as usize;
            let pixel = &image.pixels()[center..center + 3];
            if pixel[0] > 175 && pixel[1] < 70 && !colors[1] {
                colors[0] = true;
            } else if pixel[1] > 175 && pixel[0] < 70 && colors[0] {
                colors[1] = true;
            } else {
                return Err(format!(
                    "unexpected pixel {pixel:?} at {:?}",
                    frame.position()
                ));
            }
        }
        if !colors[1] {
            return Err(format!("missing color transition {colors:?}"));
        }
        Ok(())
    };
    let mut failures = Vec::new();
    let mut count = 0;
    for entry in std::fs::read_dir(std::env::var_os("PLICO_TEST_FORMATS").unwrap()).unwrap() {
        let path = entry.unwrap().path();
        count += 1;
        let result = check(&path);
        eprintln!("{path:?}: {result:?}");
        if result.is_err() {
            failures.push(path);
        }
    }
    assert!(count > 0 && failures.is_empty(), "{failures:?}");
}

#[test]
#[ignore = "tools/test-video.sh supplies alternating frames and libplacebo Vulkan"]
fn software_decode_and_rewind_concurrent_contexts() {
    let path = std::ffi::CString::new(std::env::var("PLICO_TEST_VIDEO").unwrap()).unwrap();
    let mut first = Video::open(&path).unwrap();
    let frame = first.next().unwrap().unwrap();
    first.render(&frame, Default::default()).unwrap();
    let shared = DEVICE.lock().unwrap().clone();
    let mut others = Vec::new();
    for _ in 0..3 {
        let path = path.clone();
        others.push(std::thread::spawn(move || {
            let mut video = Video::open(&path).unwrap();
            let context = video.context.clone();
            let frame = video.next().unwrap().unwrap();
            video.render(&frame, Default::default()).unwrap();
            check_alternating(Video::with_context(&path, context.clone()).unwrap(), false);
            context
        }));
    }
    let contexts: Vec<_> = others.into_iter().map(|t| t.join().unwrap()).collect();
    if shared.strong_count() > 0 {
        for context in &contexts {
            let slot = context.0.lock().unwrap();
            assert!(std::sync::Weak::ptr_eq(
                &shared,
                &Arc::downgrade(&slot.as_ref().unwrap().device)
            ));
        }
    }
    drop(contexts);
    let next = first.next().unwrap().unwrap();
    let green = first.render(&next, Default::default()).unwrap();
    assert!(green.pixels()[1] > 200);
}
