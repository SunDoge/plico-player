mod anime4k;
mod capture;
pub(crate) use capture::capture;
mod device;
mod surface;

use std::{ffi::CString, sync::mpsc, time::Duration};

use plico_desktop::WakeCallback;
use plico_renderer::ExternalSurface;
use plico_wgpu::ExternalGpuContext;

use crate::native::VideoFrame;

pub(crate) use device::window_device;

pub(crate) type Cache = std::rc::Rc<crate::placebo::ShaderCache>;

type Request =
    Box<dyn FnOnce(&mut [Option<surface::SharedVideo>; 2], &ExternalGpuContext, &Cache) + Send>;

/// Marshal native video interop to the window thread. FFmpeg, libplacebo and
/// wgpu can all submit to the same Vulkan graphics queue.
pub(crate) struct Presenter {
    gpu: ExternalGpuContext,
    cache: Cache,
    requests: mpsc::Receiver<Request>,
    // A replacement track is decoded in the spare slot before committing a switch.
    video: [Option<surface::SharedVideo>; 2],
}

impl Presenter {
    pub(crate) fn new(
        gpu: ExternalGpuContext,
        wake: WakeCallback,
        cache: Cache,
    ) -> Option<(Self, RemoteVideo)> {
        if !device::context_supported(&gpu.device) {
            return None;
        }
        let (requests, receiver) = mpsc::channel();
        Some((
            Self {
                gpu,
                cache,
                requests: receiver,
                video: [None, None],
            },
            RemoteVideo {
                requests,
                wake,
                slot: 0,
            },
        ))
    }

    pub(crate) fn poll(&mut self) {
        // One request per update keeps the window responsive while catching up.
        match self.requests.try_recv() {
            Ok(request) => request(&mut self.video, &self.gpu, &self.cache),
            Err(mpsc::TryRecvError::Disconnected) => self.video = [None, None],
            Err(mpsc::TryRecvError::Empty) => {}
        }
    }
}

pub(crate) enum RequestError {
    Closed,
    Decoder(String),
}

impl RequestError {
    fn message(self) -> String {
        match self {
            Self::Closed => "Video window was closed".into(),
            Self::Decoder(error) => error,
        }
    }
}

#[derive(Clone)]
pub(crate) struct RemoteVideo {
    slot: usize,
    requests: mpsc::Sender<Request>,
    wake: WakeCallback,
}

impl RemoteVideo {
    pub(crate) fn spare(&self) -> Self {
        Self {
            slot: 1 - self.slot,
            ..self.clone()
        }
    }

    pub(crate) fn release(&self) {
        let _ = self.request(|session, _, _| {
            *session = None;
            Ok(())
        });
    }

    pub(crate) fn open(&mut self, path: CString, index: i32) -> Result<(), RequestError> {
        self.request(move |session, gpu, cache| {
            let opened = surface::SharedVideo::track(gpu.clone(), &path, index, cache.clone())?;
            *session = Some(opened);
            Ok(())
        })
    }

    pub(crate) fn seek(&mut self, at: Duration) -> Result<(), String> {
        self.with_video(move |video| video.seek(at))
    }

    pub(crate) fn holds_at(&mut self, frame: VideoFrame, target: Duration) -> Result<bool, String> {
        self.with_video(move |video| video.holds_at(frame, target))
    }

    pub(crate) fn previous(&mut self, at: Duration) -> Result<Option<VideoFrame>, String> {
        self.with_video(move |video| video.previous(at))
    }

    pub(crate) fn next(&mut self) -> Result<Option<VideoFrame>, String> {
        self.with_video(surface::SharedVideo::next)
    }

    pub(crate) fn render(
        &mut self,
        transform: crate::native::Transform,
        geometry: crate::playback::VideoSettings,
    ) -> Result<ExternalSurface, String> {
        self.with_video(move |video| video.render(transform, geometry))
    }

    fn with_video<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&mut surface::SharedVideo) -> Result<T, String> + Send + 'static,
    ) -> Result<T, String> {
        self.request(move |session, _, _| {
            operation(session.as_mut().ok_or("Vulkan video is closed")?)
        })
        .map_err(RequestError::message)
    }

    fn request<T: Send + 'static>(
        &self,
        operation: impl FnOnce(
            &mut Option<surface::SharedVideo>,
            &ExternalGpuContext,
            &Cache,
        ) -> Result<T, String>
        + Send
        + 'static,
    ) -> Result<T, RequestError> {
        let (tx, rx) = mpsc::channel();
        let slot = self.slot;
        self.requests
            .send(Box::new(move |session, gpu, cache| {
                let _ = tx.send(operation(&mut session[slot], gpu, cache));
            }))
            .map_err(|_| RequestError::Closed)?;
        (self.wake)();
        rx.recv()
            .map_err(|_| RequestError::Closed)?
            .map_err(RequestError::Decoder)
    }
}

#[cfg(test)]
pub(crate) mod tests;

#[cfg(test)]
mod anime4k_probe;
