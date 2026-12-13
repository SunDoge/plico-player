use crate::{
    ffmpeg::{Decoder, Source, StreamIo},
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
    active: Option<Arc<StreamIo>>,
    ready: Option<(Request, Bitmap)>,
}

pub(super) struct Worker {
    slot: Arc<Mutex<Mailbox>>,
    signal: mpsc::SyncSender<()>,
    thread: JoinHandle<()>,
}

impl Worker {
    pub fn start(path: &Path, wake: Option<plico_desktop::WakeCallback>) -> Option<Self> {
        let remote = crate::media::is_url(path);
        let path = CString::new(path.as_os_str().as_encoded_bytes()).ok()?;
        let slot = Arc::new(Mutex::new(Mailbox::default()));
        let inbox = slot.clone();
        let (signal, rx) = mpsc::sync_channel(1);
        let thread = thread::Builder::new()
            .name("player-thumbnail".into())
            .spawn(move || {
                let mut network = remote.then(|| Arc::new(StreamIo::new(|_| {})));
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
                        let mut state = inbox.lock().unwrap();
                        let _ = rx.try_recv();
                        if state.wanted.is_some() {
                            state.active = network.clone();
                        }
                        state.wanted
                    };
                    let Some(request) = request else {
                        continue;
                    };
                    let result = (|| {
                        if video.is_none() || index != Some(request.index) {
                            let open = if let Some(io) = &network {
                                let source = Source {
                                    path: &path,
                                    io: Some(io),
                                };
                                Video::from_decoder(
                                    Decoder::network_preview(source, request.index)?,
                                    context.clone(),
                                )
                            } else {
                                Video::track(&path, request.index, context.clone())?
                            };
                            cursor = None;
                            index = Some(request.index);
                            video = Some(open);
                        }
                        // Finish one local sample while scrubbing. A remote sample
                        // has a dwell timer and can be abandoned on pointer motion.
                        let current = || {
                            inbox
                                .lock()
                                .unwrap()
                                .wanted
                                .is_some_and(|r| request.same_view(r))
                        };
                        decode(video.as_mut().unwrap(), &mut cursor, request, current)
                    })();
                    let mut slot = inbox.lock().unwrap();
                    let interrupted = slot.active.take().is_none() && remote;
                    if remote && (interrupted || result.is_err()) {
                        // FFmpeg may retain an interrupt error on its AVIOContext.
                        // Drop it off the UI lock and start clean on the next hover.
                        drop(slot);
                        video = None;
                        cursor = None;
                        network = Some(Arc::new(StreamIo::new(|_| {})));
                        continue;
                    }
                    if let Ok(Some(image)) = result
                        && slot.wanted.is_some_and(|r| request.same_view(r))
                    {
                        slot.ready = Some((request, image));
                        drop(slot);
                        if let Some(wake) = &wake {
                            wake();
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
        if let Some(io) = slot.active.take() {
            io.cancel();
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
        Some(frame) if request.at >= frame.position() && video.holds_at(frame, request.at)? => {
            *cursor = Some(frame);
            let field = frame.at(request.geometry.deinterlace, request.at);
            return video.thumbnail(&field, request.geometry).map(Some);
        }
        Some(frame)
            if request.at >= frame.ends_at()
                && request.at - frame.ends_at() <= Duration::from_millis(250) => {}
        _ => video.seek(request.at)?,
    }
    while current() {
        let Some(frame) = video.next()? else { break };
        if video.holds_at(frame, request.at)? && current() {
            *cursor = Some(frame);
            let field = frame.at(request.geometry.deinterlace, request.at);
            return video.thumbnail(&field, request.geometry).map(Some);
        }
    }
    Ok(None)
}
