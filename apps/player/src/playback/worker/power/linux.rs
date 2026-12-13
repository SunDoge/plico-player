use std::{collections::HashMap, time::Duration};
use zbus::{
    blocking::{Connection, connection::Builder},
    zvariant::{OwnedObjectPath, Value},
};

pub(super) const DESKTOP: &str = "org.freedesktop.portal.Desktop";
pub(super) const SAVER: &str = "org.freedesktop.ScreenSaver";
pub(super) const REASON: &str = "Playing media";
const SUSPEND: u32 = 4;
const IDLE: u32 = 8;

enum Request {
    Portal(OwnedObjectPath),
    Saver(u32),
}

pub(super) struct Lease(Connection, Request);

impl Lease {
    pub(super) fn acquire(video: bool) -> zbus::Result<Self> {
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
