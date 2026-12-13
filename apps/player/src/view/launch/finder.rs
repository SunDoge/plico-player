//! Winit leaves NSApplicationDelegate to the application. Install it after
//! EventLoop::new but before run_app so cold Finder launches arrive too.
use super::Request;
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained,
    runtime::ProtocolObject,
};
use objc2_app_kit::{NSApplication, NSApplicationDelegate};
use objc2_foundation::{NSArray, NSObject, NSObjectProtocol, NSURL};
use plico_desktop::WakeCallback;
use std::{path::PathBuf, sync::mpsc};

struct Inbox {
    send: mpsc::SyncSender<Request>,
    wake: WakeCallback,
}

fn selection(urls: &NSArray<NSURL>) -> Vec<PathBuf> {
    urls.iter()
        .filter(|url| url.isFileURL())
        .filter_map(|url| url.to_file_path())
        .filter(|path| path.is_absolute())
        .collect()
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "PlicoPlayerFinderDelegate"]
    #[ivars = Inbox]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}
    unsafe impl NSApplicationDelegate for Delegate {
        #[unsafe(method(application:openURLs:))]
        fn open(&self, _app: &NSApplication, urls: &NSArray<NSURL>) {
            let files = selection(urls);
            if files.is_empty() {
                return;
            }
            let inbox = self.ivars();
            if inbox
                .send
                .try_send(Request {
                    files,
                    append: false,
                })
                .is_ok()
            {
                (inbox.wake)();
            } else {
                eprintln!("Plico Player: file open queue is full or closed");
            }
        }
    }
);

pub(crate) struct Launcher {
    pub(super) receive: mpsc::Receiver<Request>,
    send: mpsc::SyncSender<Request>,
    // NSApplication holds only a weak delegate reference.
    delegate: Option<Retained<Delegate>>,
}

impl Launcher {
    pub(crate) fn new() -> Self {
        let (send, receive) = mpsc::sync_channel(16);
        Self {
            send,
            receive,
            delegate: None,
        }
    }

    pub(in crate::view) fn connect(&mut self, wake: WakeCallback) {
        let Some(main) = MainThreadMarker::new() else {
            return;
        };
        let app = NSApplication::sharedApplication(main);
        if app.delegate().is_some() {
            return;
        }
        let allocated = Delegate::alloc(main).set_ivars(Inbox {
            send: self.send.clone(),
            wake,
        });
        // SAFETY: NSObject init on the main thread, after initializing Rust ivars.
        let delegate: Retained<Delegate> = unsafe { msg_send![super(allocated), init] };
        app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        self.delegate = Some(delegate);
    }
}

#[test]
fn finder_preserves_local_order_and_ignores_network_urls() {
    use objc2_foundation::NSString;
    let urls = [
        "file:///tmp/a%20b.mkv",
        "https://example.test/file.mp4",
        "file:///tmp/b.srt",
    ]
    .map(|raw| NSURL::URLWithString(&NSString::from_str(raw)).unwrap());
    assert_eq!(
        selection(&NSArray::from_retained_slice(&urls)),
        [PathBuf::from("/tmp/a b.mkv"), PathBuf::from("/tmp/b.srt")]
    );
}
