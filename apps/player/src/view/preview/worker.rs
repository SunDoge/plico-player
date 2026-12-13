use crate::{
    native::{Video, VideoFrame},
    playback::VideoSettings,
};
use plico::Bitmap;
use std::{
    ffi::CString,
    path::Path,
    sync::{Arc, Mutex, mpsc},
    thread::{self, JoinHandle},
    time::Duration,
};

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) struct Request {
    pub at: Duration,
    pub index: i32,
    pub geometry: VideoSettings,
}

impl Request {
    pub(super) fn same_view(self, other: Self) -> bool {
        self.index == other.index && self.geometry == other.geometry
    }
}

#[derive(Default)]
struct Mailbox {
    wanted: Option<Request>,
    ready: Option<(Request, Bitmap)>,
}

pub(super) struct Worker {
    slot: Arc<Mutex<Mailbox>>,
    signal: mpsc::SyncSender<()>,
    thread: JoinHandle<()>,
}

impl Worker {
    pub fn start(path: &Path, wake: Option<plico_desktop::WakeCallback>) -> Option<Self> {
        let path = CString::new(path.as_os_str().as_encoded_bytes()).ok()?;
        let slot = Arc::new(Mutex::new(Mailbox::default()));
        let inbox = slot.clone();
        let (signal, rx) = mpsc::sync_channel(1);
        let thread = thread::Builder::new()
            .name("player-thumbnail".into())
            .spawn(move || {
                let mut video = None;
                let mut index = None;
                let mut cursor = None;
                let mut context = crate::native::RenderContext::default();
                loop {
                    match rx.recv_timeout(Duration::from_secs(8)) {
                        Ok(()) => (),
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            video = None;
                            cursor = None;
                            context = Default::default();
                            continue;
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                    // A newer pointer move can arrive between recv and locking the slot.
                    let request = {
                        let state = inbox.lock().unwrap();
                        let _ = rx.try_recv();
                        state.wanted
                    };
                    let Some(request) = request else {
                        continue;
                    };
                    if video.is_none() || index != Some(request.index) {
                        let Ok(open) = Video::track(&path, request.index, context.clone()) else {
                            eprintln!("Timeline thumbnails unavailable for this file");
                            continue;
                        };
                        cursor = None;
                        index = Some(request.index);
                        video = Some(open);
                    }
                    // Finish one sample while scrubbing. Cancelling every seek on
                    // pointer motion can starve the preview until the mouse stops.
                    let current = || {
                        inbox
                            .lock()
                            .unwrap()
                            .wanted
                            .is_some_and(|r| request.same_view(r))
                    };
                    if let Ok(Some(image)) =
                        decode(video.as_mut().unwrap(), &mut cursor, request, current)
                    {
                        let mut slot = inbox.lock().unwrap();
                        if slot.wanted.is_some_and(|r| request.same_view(r)) {
                            slot.ready = Some((request, image));
                            drop(slot);
                            if let Some(wake) = &wake {
                                wake();
                            }
                        }
                    }
                }
            })
            .ok()?;
        Some(Self {
            slot,
            signal,
            thread,
        })
    }

    pub fn request(&self, request: Option<Request>) {
        let mut slot = self.slot.lock().unwrap();
        if slot.wanted == request {
            return;
        }
        slot.wanted = request;
        if request.is_some() {
            // A queued notification already points at the newest request.
            let _ = self.signal.try_send(());
        }
    }

    pub fn take(&self) -> Option<(Request, Bitmap)> {
        self.slot.lock().unwrap().ready.take()
    }

    pub fn stop(self) -> JoinHandle<()> {
        self.request(None);
        drop(self.signal);
        self.thread
    }
}

fn decode(
    video: &mut Video,
    cursor: &mut Option<VideoFrame>,
    request: Request,
    current: impl Fn() -> bool,
) -> Result<Option<Bitmap>, String> {
    if !current() {
        return Ok(None);
    }
    // Only the current decoder frame can be rendered. Taking the cursor
    // invalidates it on a failed seek, cancellation, or an early EOF.
    match cursor.take() {
        Some(frame) if (frame.position()..frame.ends_at()).contains(&request.at) => {
            *cursor = Some(frame);
            return video.thumbnail(&frame, request.geometry).map(Some);
        }
        Some(frame)
            if request.at >= frame.ends_at()
                && request.at - frame.ends_at() <= Duration::from_millis(250) => {}
        _ => video.seek(request.at)?,
    }
    while current() {
        let Some(frame) = video.next()? else { break };
        if frame.ends_at() > request.at && current() {
            *cursor = Some(frame);
            return video.thumbnail(&frame, request.geometry).map(Some);
        }
    }
    Ok(None)
}
