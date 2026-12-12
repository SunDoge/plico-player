mod device;
mod surface;

use std::{ffi::CString, sync::mpsc, time::Duration};

use plico_desktop::WakeCallback;
use plico_renderer::ExternalSurface;
use plico_wgpu::ExternalGpuContext;

use crate::native::VideoFrame;

pub(crate) use device::window_device;

type Request = Box<dyn FnOnce(&mut Option<surface::SharedVideo>, &ExternalGpuContext) + Send>;

/// Marshal native video interop to the window thread. FFmpeg, libplacebo and
/// wgpu can all submit to the same Vulkan graphics queue.
pub(crate) struct Presenter {
    gpu: ExternalGpuContext,
    requests: mpsc::Receiver<Request>,
    video: Option<surface::SharedVideo>,
}

impl Presenter {
    pub(crate) fn new(gpu: ExternalGpuContext, wake: WakeCallback) -> Option<(Self, RemoteVideo)> {
        if !device::context_supported(&gpu.device) {
            return None;
        }
        let (requests, receiver) = mpsc::channel();
        Some((
            Self {
                gpu,
                requests: receiver,
                video: None,
            },
            RemoteVideo { requests, wake },
        ))
    }

    pub(crate) fn poll(&mut self) {
        // One request per update keeps the window responsive while catching up.
        match self.requests.try_recv() {
            Ok(request) => request(&mut self.video, &self.gpu),
            Err(mpsc::TryRecvError::Disconnected) => self.video = None,
            Err(mpsc::TryRecvError::Empty) => {}
        }
    }
}

pub(crate) struct RemoteVideo {
    requests: mpsc::Sender<Request>,
    wake: WakeCallback,
}

impl RemoteVideo {
    pub(crate) fn open(&mut self, path: CString) -> Result<(Option<Duration>, bool), String> {
        self.request(move |session, gpu| {
            let mut opened = surface::SharedVideo::open(gpu.clone(), &path)?;
            let info = opened.info();
            *session = Some(opened);
            Ok(info)
        })
    }

    pub(crate) fn seek(&mut self, at: Duration) -> Result<(), String> {
        self.with_video(move |video| video.seek(at))
    }

    pub(crate) fn next(&mut self) -> Result<Option<VideoFrame>, String> {
        self.with_video(surface::SharedVideo::next)
    }

    pub(crate) fn render(&mut self, size: [u32; 2]) -> Result<ExternalSurface, String> {
        self.with_video(move |video| video.render(size))
    }

    fn with_video<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&mut surface::SharedVideo) -> Result<T, String> + Send + 'static,
    ) -> Result<T, String> {
        self.request(move |session, _| operation(session.as_mut().ok_or("Vulkan video is closed")?))
    }

    fn request<T: Send + 'static>(
        &self,
        operation: impl FnOnce(
            &mut Option<surface::SharedVideo>,
            &ExternalGpuContext,
        ) -> Result<T, String>
        + Send
        + 'static,
    ) -> Result<T, String> {
        let (tx, rx) = mpsc::channel();
        self.requests
            .send(Box::new(move |session, gpu| {
                let _ = tx.send(operation(session, gpu));
            }))
            .map_err(|_| "Video window was closed")?;
        (self.wake)();
        rx.recv()
            .map_err(|_| "Video window was closed".into())
            .and_then(|result| result)
    }
}

#[cfg(test)]
mod tests;
