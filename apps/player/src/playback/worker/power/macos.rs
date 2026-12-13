//! Same playback activity policy as MyGO internal/darwin/power.go (e577a4d7).
//! The token never leaves its worker thread.
use objc2::{
    rc::{Retained, autoreleasepool},
    runtime::ProtocolObject,
};
use objc2_foundation::{NSActivityOptions, NSObjectProtocol, NSProcessInfo, NSString};

pub(super) struct Lease(Retained<ProtocolObject<dyn NSObjectProtocol>>);

fn options(video: bool) -> NSActivityOptions {
    let mut flags = NSActivityOptions::IdleSystemSleepDisabled;
    if video {
        flags |= NSActivityOptions::IdleDisplaySleepDisabled;
    }
    flags
}

impl Lease {
    pub(super) fn acquire(video: bool) -> Result<Self, std::convert::Infallible> {
        Ok(autoreleasepool(|_| {
            let reason = NSString::from_str(if video {
                "Playing video"
            } else {
                "Playing audio"
            });
            Self(
                NSProcessInfo::processInfo()
                    .beginActivityWithOptions_reason(options(video), &reason),
            )
        }))
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        autoreleasepool(|_| {
            // SAFETY: beginActivity returned this token. Its sole owner ends it once.
            unsafe { NSProcessInfo::processInfo().endActivity(&self.0) };
        });
    }
}

#[test]
fn only_video_requests_display_wake() {
    for video in [false, true] {
        let flags = options(video);
        assert!(flags.contains(NSActivityOptions::IdleSystemSleepDisabled));
        assert_eq!(
            flags.contains(NSActivityOptions::IdleDisplaySleepDisabled),
            video
        );
        drop(Lease::acquire(video).unwrap());
    }
}
