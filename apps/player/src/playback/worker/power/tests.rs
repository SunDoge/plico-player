use super::{
    linux::{DESKTOP, REASON, SAVER},
    *,
};
use crate::playback::{Playback, Start, State};
use std::{collections::HashMap, time::Duration};
use zbus::zvariant::OwnedValue;
use zbus::{blocking::connection::Builder, zvariant::OwnedObjectPath};

const HANDLE: &str = "/org/freedesktop/portal/desktop/request/player/test";

struct Portal(mpsc::Sender<u32>);

#[zbus::interface(name = "org.freedesktop.portal.Inhibit")]
impl Portal {
    fn inhibit(
        &self,
        window: &str,
        flags: u32,
        options: HashMap<String, OwnedValue>,
    ) -> OwnedObjectPath {
        assert!(window.is_empty());
        assert!(options.contains_key("reason"));
        self.0.send(flags).unwrap();
        OwnedObjectPath::try_from(HANDLE).unwrap()
    }
}

struct Handle(mpsc::Sender<u32>);
#[zbus::interface(name = "org.freedesktop.portal.Request")]
impl Handle {
    fn close(&self) {
        self.0.send(0).unwrap();
    }
}

struct Denied;
#[zbus::interface(name = "org.freedesktop.portal.Inhibit")]
impl Denied {
    fn inhibit(
        &self,
        _window: &str,
        _flags: u32,
        _options: HashMap<String, OwnedValue>,
    ) -> zbus::fdo::Result<OwnedObjectPath> {
        Err(zbus::fdo::Error::AccessDenied("Disabled by desktop".into()))
    }
}

struct Saver(mpsc::Sender<u32>);
#[zbus::interface(name = "org.freedesktop.ScreenSaver")]
impl Saver {
    fn inhibit(&self, app: &str, reason: &str) -> u32 {
        assert_eq!((app, reason), ("Plico Player", REASON));
        self.0.send(8).unwrap();
        37
    }

    #[zbus(name = "UnInhibit")]
    fn release(&self, cookie: u32) {
        assert_eq!(cookie, 37);
        self.0.send(0).unwrap();
    }
}

#[test]
#[ignore = "tools/test-power.sh starts an isolated D-Bus session with a video fixture"]
fn playback_power_lifecycle() {
    let file = std::path::PathBuf::from(std::env::var_os("PLICO_TEST_POWER_VIDEO").unwrap());
    let (tx, rx) = mpsc::channel();
    let expect = |flags| assert_eq!(rx.recv_timeout(Duration::from_secs(6)).unwrap(), flags);
    let portal = Builder::session()
        .unwrap()
        .serve_at("/org/freedesktop/portal/desktop", Portal(tx.clone()))
        .unwrap()
        .serve_at(HANDLE, Handle(tx.clone()))
        .unwrap()
        .name(DESKTOP)
        .unwrap()
        .build()
        .unwrap();
    let player = Playback::open(
        &file,
        Start {
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            hardware_decode: true,
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            keep_awake: Default::default(),
            web_title: None,
            web_audio: None,
            geometry: Default::default(),
            angle: None,
            caption_setup: Default::default(),
            soundtracks: None,
            attachments: Vec::new(),
            retry: None,
            output: None,
            render_context: Default::default(),
            mix: Default::default(),
            equalizer: Default::default(),
            languages: Default::default(),
            auto_subtitles: false,
            gain: 0.,
            speed: Default::default(),
            position: Duration::ZERO,
            paused: true,
        },
        None,
        None,
    )
    .unwrap();
    let start = std::time::Instant::now();
    while player.snapshot().state != State::Paused {
        assert_ne!(
            player.snapshot().state,
            State::Failed,
            "{:?}",
            player.snapshot().error
        );
        assert!(start.elapsed() < Duration::from_secs(8));
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(rx.try_recv().is_err());
    player.toggle();
    expect(12);
    player.set_keep_awake(KeepAwake::Never);
    expect(0);
    player.set_keep_awake(KeepAwake::Video);
    expect(12);
    player.toggle();
    expect(0);
    player.seek(Duration::from_millis(2600));
    player.toggle();
    expect(12);
    expect(0);
    assert_eq!(player.snapshot().state, State::Ended);
    player.toggle();
    expect(12);
    player.stop().join().unwrap();
    expect(0);

    let mut music = PlaybackPower::default();
    music.update(KeepAwake::Video, true, false);
    assert!(music.sender.is_none());
    music.update(KeepAwake::Playing, true, false);
    expect(4);
    music.update(KeepAwake::Playing, true, true);
    expect(0);
    expect(12);
    music.update(KeepAwake::Playing, true, false);
    expect(0);
    expect(4);
    drop(music);
    expect(0);

    // Keep the name occupied so D-Bus cannot auto-start the system portal.
    portal
        .object_server()
        .remove::<Portal, _>("/org/freedesktop/portal/desktop")
        .unwrap();
    let _saver = Builder::session()
        .unwrap()
        .serve_at("/org/freedesktop/ScreenSaver", Saver(tx))
        .unwrap()
        .name(SAVER)
        .unwrap()
        .build()
        .unwrap();
    assert!(Lease::acquire(false).is_err());
    let mut video = PlaybackPower::default();
    video.update(KeepAwake::Playing, true, true);
    expect(8);
    video.update(KeepAwake::Playing, true, true);
    video.update(KeepAwake::Playing, false, true);
    expect(0);

    portal
        .object_server()
        .at("/org/freedesktop/portal/desktop", Denied)
        .unwrap();
    assert!(
        matches!(Lease::acquire(true), Err(zbus::Error::MethodError(name,_,_)) if name.as_str() == "org.freedesktop.DBus.Error.AccessDenied")
    );
    assert!(rx.try_recv().is_err());
}
