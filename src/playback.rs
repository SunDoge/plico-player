use std::{
    ffi::CString,
    path::Path,
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};

use plico::Bitmap;
use snafu::Snafu;

mod video;
mod worker;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum State {
    #[default]
    Loading,
    Paused,
    Playing,
    Ended,
    Failed,
}

#[derive(Clone)]
pub(crate) enum Picture {
    Bitmap(Bitmap),
    #[cfg(target_os = "linux")]
    External(plico_renderer::ExternalSurface),
}

#[derive(Clone, Default)]
pub(crate) struct Snapshot {
    pub(crate) state: State,
    pub(crate) wants_playback: bool,
    pub(crate) position: Duration,
    pub(crate) duration: Option<Duration>,
    pub(crate) seekable: bool,
    pub(crate) frame: Option<Picture>,
    pub(crate) error: Option<String>,
}

#[derive(Debug, Snafu)]
pub(crate) enum Error {
    #[snafu(display("Could not resolve video path: {source}"))]
    Resolve { source: std::io::Error },
    #[snafu(display("Invalid video path: {source}"))]
    Path { source: std::ffi::NulError },
    #[snafu(display("Could not start the playback worker: {source}"))]
    Worker { source: std::io::Error },
}

enum Command {
    Toggle,
    Seek(Duration),
    Mute(bool),
}

#[derive(Default)]
struct Events {
    snapshot: Snapshot,
    dirty: bool,
    wake: Option<plico_desktop::WakeCallback>,
}

pub(crate) struct Playback {
    tx: mpsc::Sender<Command>,
    events: Arc<Mutex<Events>>,
}

impl Playback {
    pub(crate) fn open(
        path: &Path,
        muted: bool,
        wake: Option<plico_desktop::WakeCallback>,
        #[cfg(target_os = "linux")] remote: Option<crate::gpu::RemoteVideo>,
    ) -> Result<Self, Error> {
        let path = std::path::absolute(path).map_err(|source| Error::Resolve { source })?;
        let path = CString::new(path.as_os_str().as_encoded_bytes())
            .map_err(|source| Error::Path { source })?;
        let (tx, rx) = mpsc::channel();
        let events = Arc::new(Mutex::new(Events {
            snapshot: Snapshot {
                wants_playback: true,
                ..Snapshot::default()
            },
            wake,
            ..Events::default()
        }));
        let updates = Arc::clone(&events);
        std::thread::Builder::new()
            .name("plico-player".into())
            .spawn(move || {
                if let Err(error) = worker::run(
                    &path,
                    muted,
                    rx,
                    &updates,
                    #[cfg(target_os = "linux")]
                    remote,
                ) {
                    publish(&updates, |snapshot| {
                        snapshot.state = State::Failed;
                        snapshot.wants_playback = false;
                        snapshot.error = Some(error);
                    });
                }
            })
            .map_err(|source| Error::Worker { source })?;
        Ok(Self { tx, events })
    }

    pub(crate) fn snapshot(&self) -> Snapshot {
        self.events.lock().unwrap().snapshot.clone()
    }

    pub(crate) fn set_wake_callback(&self, wake: plico_desktop::WakeCallback) {
        self.events.lock().unwrap().wake = Some(wake);
    }

    pub(crate) fn take_update(&self) -> bool {
        std::mem::take(&mut self.events.lock().unwrap().dirty)
    }

    pub(crate) fn toggle(&self) {
        let _ = self.tx.send(Command::Toggle);
    }

    pub(crate) fn seek(&self, position: Duration) {
        let _ = self.tx.send(Command::Seek(position));
    }

    pub(crate) fn set_muted(&self, muted: bool) {
        let _ = self.tx.send(Command::Mute(muted));
    }
}

fn publish(events: &Mutex<Events>, apply: impl FnOnce(&mut Snapshot)) {
    let wake = {
        let mut events = events.lock().unwrap();
        apply(&mut events.snapshot);
        if std::mem::replace(&mut events.dirty, true) {
            None
        } else {
            events.wake.clone()
        }
    };
    if let Some(wake) = wake {
        wake();
    }
}
