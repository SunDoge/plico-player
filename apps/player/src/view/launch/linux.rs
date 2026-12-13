//! Optional local-file handoff on the Linux desktop session bus.
//! Separate from MPRIS so it works before the first track is loaded.
use super::*;
use plico_desktop::WakeCallback;
use std::{
    ffi::OsString,
    os::unix::ffi::{OsStrExt, OsStringExt},
    sync::{Arc, OnceLock, mpsc},
};
use zbus::{blocking::connection::Builder, fdo};

const NAME: &str = "dev.naiwa.PlicoPlayer";
const PATH: &str = "/dev/naiwa/PlicoPlayer";
type Wake = Arc<OnceLock<WakeCallback>>;

struct Endpoint {
    send: mpsc::SyncSender<Request>,
    wake: Wake,
}

#[zbus::interface(name = "dev.naiwa.PlicoPlayer")]
impl Endpoint {
    fn open_files(&self, paths: Vec<Vec<u8>>, append: bool) -> fdo::Result<()> {
        if paths.len() > 4096 || paths.iter().map(Vec::len).sum::<usize>() > 1024 * 1024 {
            return Err(fdo::Error::LimitsExceeded("Selection too large".into()));
        }
        let mut files = Vec::with_capacity(paths.len());
        for bytes in paths {
            let path = PathBuf::from(OsString::from_vec(bytes));
            if !path.is_absolute() || path.as_os_str().as_bytes().contains(&0) {
                return Err(fdo::Error::InvalidArgs("Expected local paths".into()));
            }
            files.push(path);
        }
        self.send
            .try_send(Request { files, append })
            .map_err(|_| fdo::Error::Failed("Player busy".into()))?;
        if let Some(wake) = self.wake.get() {
            wake();
        }
        Ok(())
    }
}

pub(crate) struct Launcher {
    _bus: zbus::blocking::Connection,
    pub(super) receive: mpsc::Receiver<Request>,
    wake: Wake,
}

impl Launcher {
    // Claim the name before initializing the renderer. A second launch can
    // enqueue a request even while the first window is still starting.
    pub(crate) fn acquire(files: &[PathBuf], append: bool) -> zbus::Result<Option<Self>> {
        let (send, receive) = mpsc::sync_channel(16);
        let wake = Wake::default();
        let bus = Builder::session()?
            .method_timeout(Duration::from_secs(3))
            .serve_at(
                PATH,
                Endpoint {
                    send,
                    wake: wake.clone(),
                },
            )?
            .build()?;
        match bus.request_name_with_flags(NAME, fdo::RequestNameFlags::DoNotQueue.into()) {
            Ok(_) => Ok(Some(Self {
                _bus: bus,
                receive,
                wake,
            })),
            Err(zbus::Error::NameTaken) => {
                let paths: Vec<_> = files
                    .iter()
                    .map(|path| std::path::absolute(path).map(|p| p.into_os_string().into_vec()))
                    .collect::<std::io::Result<_>>()?;
                bus.call_method(Some(NAME), PATH, Some(NAME), "OpenFiles", &(paths, append))?;
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    pub(in crate::view) fn connect(&self, wake: WakeCallback) {
        let _ = self.wake.set(wake.clone());
        wake();
    }
}
