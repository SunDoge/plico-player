//! Keep video visible during playback, including when only PiP is visible.
//! Policy follows MyGO internal/linux/power.go (e577a4d7). A session owns
//! one asynchronous client so desktop IPC never stalls decoding or audio.
use std::{collections::HashMap, sync::mpsc, time::Duration};
use zbus::{
    blocking::{Connection, connection::Builder},
    zvariant::{OwnedObjectPath, Value},
};

const DESKTOP: &str = "org.freedesktop.portal.Desktop";
const SAVER: &str = "org.freedesktop.ScreenSaver";
const REASON: &str = "Playing media";
const SUSPEND: u32 = 4;
const IDLE: u32 = 8;

#[derive(Default)]
pub(super) struct PlaybackPower {
    active: bool,
    sender: Option<mpsc::Sender<bool>>,
}

impl PlaybackPower {
    pub(super) fn update(&mut self, playing: bool, video: bool) {
        if self.active == playing {
            return;
        }
        self.active = playing;
        if playing && self.sender.is_none() {
            let (tx, rx) = mpsc::channel();
            if std::thread::Builder::new()
                .name("playback-power".into())
                .spawn(move || run(rx, video))
                .is_ok()
            {
                self.sender = Some(tx);
            }
        }
        if let Some(sender) = &self.sender {
            let _ = sender.send(playing);
        }
    }
}

fn run(rx: mpsc::Receiver<bool>, video: bool) {
    let mut lease = None;
    while let Ok(mut playing) = rx.recv() {
        // Ignore intermediate toggles queued during a slow portal call.
        for next in rx.try_iter() {
            playing = next;
        }
        if !playing {
            lease = None;
        } else if lease.is_none() {
            lease = Lease::acquire(video).ok();
        }
    }
    // Disconnection on stop, decoder failure or file switch drops the lease.
}

enum Request {
    Portal(OwnedObjectPath),
    Saver(u32),
}

struct Lease(Connection, Request);

impl Lease {
    fn acquire(video: bool) -> zbus::Result<Self> {
        let bus = Builder::session()?
            .method_timeout(Duration::from_secs(2))
            .build()?;
        let flags = if video { SUSPEND | IDLE } else { SUSPEND };
        let options = HashMap::from([("reason", Value::from(REASON))]);
        let response = bus.call_method(
            Some(DESKTOP),
            "/org/freedesktop/portal/desktop",
            Some("org.freedesktop.portal.Inhibit"),
            "Inhibit",
            &("", flags, options),
        );
        match response {
            Ok(reply) => Ok(Self(bus, Request::Portal(reply.body().deserialize()?))),
            // A screensaver cookie would unnecessarily keep the display on for music.
            // Respect portal refusals. Only fall back when the API is missing.
            Err(err) if !video || !portal_missing(&err) => Err(err),
            Err(_) => {
                let reply = bus.call_method(
                    Some(SAVER),
                    "/org/freedesktop/ScreenSaver",
                    Some(SAVER),
                    "Inhibit",
                    &("Plico Player", REASON),
                )?;
                Ok(Self(bus, Request::Saver(reply.body().deserialize()?)))
            }
        }
    }
}

fn portal_missing(err: &zbus::Error) -> bool {
    matches!(err, zbus::Error::MethodError(name, _, _) if matches!(name.as_str(),
        "org.freedesktop.DBus.Error.ServiceUnknown"
        | "org.freedesktop.DBus.Error.NameHasNoOwner"
        | "org.freedesktop.DBus.Error.UnknownMethod"
        | "org.freedesktop.DBus.Error.UnknownObject"
        | "org.freedesktop.DBus.Error.UnknownInterface"
        | "org.freedesktop.portal.Error.NotImplemented"))
}

impl Drop for Lease {
    fn drop(&mut self) {
        let _ = match &self.1 {
            Request::Portal(path) => self.0.call_method(
                Some(DESKTOP),
                path.as_str(),
                Some("org.freedesktop.portal.Request"),
                "Close",
                &(),
            ),
            Request::Saver(cookie) => self.0.call_method(
                Some(SAVER),
                "/org/freedesktop/ScreenSaver",
                Some(SAVER),
                "UnInhibit",
                &(cookie,),
            ),
        };
    }
}

#[cfg(test)]
mod tests;
