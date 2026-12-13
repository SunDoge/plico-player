use super::*;
use plico_desktop::WakeCallback;
use std::collections::HashMap;
use zbus::{blocking::connection::Builder, fdo, zvariant::Value};

const PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
type Properties = HashMap<&'static str, Value<'static>>;

#[derive(Clone)]
struct Controls(mpsc::SyncSender<Command>, WakeCallback);

impl Controls {
    fn send(&self, cmd: Command) -> fdo::Result<()> {
        self.0
            .try_send(cmd)
            .map_err(|_| fdo::Error::Failed("Player unavailable".into()))?;
        (self.1)();
        Ok(())
    }
}

struct Root(Controls);

#[zbus::interface(name = "org.mpris.MediaPlayer2")]
impl Root {
    fn raise(&self) -> fdo::Result<()> {
        self.0.send(Command::Window(WindowCommand::Show))
    }
    fn quit(&self) -> fdo::Result<()> {
        self.0.send(Command::Window(WindowCommand::Close))
    }
    #[zbus(property)]
    fn can_quit(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_raise(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn has_track_list(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn identity(&self) -> &str {
        "Plico Player"
    }
    #[zbus(property)]
    fn desktop_entry(&self) -> &str {
        "plico-player"
    }
    #[zbus(property)]
    fn supported_uri_schemes(&self) -> Vec<String> {
        vec![]
    }
    #[zbus(property)]
    fn supported_mime_types(&self) -> Vec<String> {
        vec![]
    }
}

struct Player(Controls, Arc<Mutex<Status>>);

fn metadata(track: &Track) -> Properties {
    let mut props = Properties::new();
    props.insert("mpris:trackid", Value::from(track.id.clone()));
    if let Some(url) = track.art_url() {
        props.insert("mpris:artUrl", Value::from(url));
    }
    props.insert("xesam:title", Value::from(track.title.clone()));
    if let Some(d) = track.duration {
        props.insert("mpris:length", micros(d).into());
    }
    if let Some(artist) = &track.artist {
        props.insert("xesam:artist", Value::from(vec![artist.clone()]));
    }
    if let Some(album) = &track.album {
        props.insert("xesam:album", Value::from(album.clone()));
    }
    props
}

fn loop_status(repeat: Repeat) -> &'static str {
    match repeat {
        Repeat::Off => "None",
        Repeat::All => "Playlist",
        Repeat::One => "Track",
    }
}

#[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
impl Player {
    fn play(&self) -> fdo::Result<()> {
        self.0.send(Command::Play(true))
    }
    fn pause(&self) -> fdo::Result<()> {
        self.0.send(Command::Play(false))
    }
    fn play_pause(&self) -> fdo::Result<()> {
        self.0.send(Command::Toggle)
    }
    fn stop(&self) -> fdo::Result<()> {
        self.0.send(Command::Stop)
    }
    fn previous(&self) -> fdo::Result<()> {
        self.0.send(Command::Skip(false))
    }
    fn next(&self) -> fdo::Result<()> {
        self.0.send(Command::Skip(true))
    }
    fn seek(&self, offset: i64) -> fdo::Result<()> {
        self.0.send(Command::Seek(offset))
    }
    fn set_position(&self, track_id: OwnedObjectPath, position: i64) -> fdo::Result<()> {
        self.0.send(Command::SetPosition(track_id, position))
    }
    fn open_uri(&self, _uri: &str) -> fdo::Result<()> {
        Err(fdo::Error::NotSupported("Open media in the player".into()))
    }
    #[zbus(signal)]
    async fn seeked(
        emitter: &zbus::object_server::SignalEmitter<'_>,
        position: i64,
    ) -> zbus::Result<()>;
    #[zbus(property)]
    fn playback_status(&self) -> &'static str {
        self.1.lock().unwrap().transport.status
    }
    #[zbus(property)]
    fn metadata(&self) -> Properties {
        let track = self.1.lock().unwrap().track.clone();
        metadata(&track)
    }
    #[zbus(property(emits_changed_signal = "false"))]
    fn position(&self) -> i64 {
        self.1.lock().unwrap().position
    }
    // The UI publishes the committed value asynchronously through serve().
    #[zbus(property(emits_changed_signal = "false"))]
    fn volume(&self) -> f64 {
        f64::from(self.1.lock().unwrap().transport.volume) / 100.
    }
    #[zbus(property)]
    fn set_volume(&mut self, volume: f64) -> fdo::Result<()> {
        if !volume.is_finite() {
            return Err(fdo::Error::InvalidArgs("Invalid volume".into()));
        }
        // The UI applies the configured ceiling to every input, including MPRIS.
        self.0.send(Command::Volume((volume * 100.).round() as u8))
    }
    #[zbus(property)]
    fn minimum_rate(&self) -> f64 {
        Speed::MIN.factor()
    }
    #[zbus(property)]
    fn maximum_rate(&self) -> f64 {
        Speed::MAX.factor()
    }
    // The UI publishes the committed value asynchronously through serve().
    #[zbus(property(emits_changed_signal = "false"))]
    fn rate(&self) -> f64 {
        self.1.lock().unwrap().transport.speed.factor()
    }
    #[zbus(property)]
    fn set_rate(&mut self, rate: f64) -> fdo::Result<()> {
        if rate == 0. {
            return self.pause();
        }
        let speed = Speed::from_factor(rate)
            .ok_or_else(|| fdo::Error::InvalidArgs("Unsupported playback rate".into()))?;
        self.0.send(Command::Rate(speed))
    }
    #[zbus(property(emits_changed_signal = "false"))]
    fn loop_status(&self) -> &'static str {
        loop_status(self.1.lock().unwrap().transport.repeat)
    }
    #[zbus(property)]
    fn set_loop_status(&mut self, value: &str) -> fdo::Result<()> {
        let repeat = match value {
            "None" => Repeat::Off,
            "Playlist" => Repeat::All,
            "Track" => Repeat::One,
            _ => return Err(fdo::Error::InvalidArgs("Unknown repeat mode".into())),
        };
        self.0.send(Command::Repeat(repeat))
    }
    #[zbus(property(emits_changed_signal = "false"))]
    fn shuffle(&self) -> bool {
        self.1.lock().unwrap().transport.shuffle
    }
    #[zbus(property)]
    fn set_shuffle(&mut self, shuffle: bool) -> fdo::Result<()> {
        self.0.send(Command::Shuffle(shuffle))
    }
    #[zbus(property)]
    fn can_play(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_pause(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_control(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        self.1.lock().unwrap().transport.previous
    }
    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        self.1.lock().unwrap().transport.next
    }
    #[zbus(property)]
    fn can_seek(&self) -> bool {
        self.1.lock().unwrap().transport.seekable
    }
}

pub(super) fn start(initial: Status, wake: WakeCallback) -> Link {
    let (tx, commands) = mpsc::sync_channel(32);
    let (notify, rx) = mpsc::sync_channel(1);
    let state = Arc::new(Mutex::new(initial));
    let player = Player(Controls(tx, wake), state.clone());
    let _ = std::thread::Builder::new()
        .name("mpris".into())
        .spawn(move || {
            let _ = serve(player, rx);
        });
    Link {
        commands,
        state,
        notify,
    }
}

fn serve(player: Player, rx: mpsc::Receiver<()>) -> zbus::Result<()> {
    let state = player.1.clone();
    let mut previous = state.lock().unwrap().clone();
    let bus = Builder::session()?
        .serve_at(PATH, Root(player.0.clone()))?
        .serve_at(PATH, player)?
        .name(format!(
            "org.mpris.MediaPlayer2.plico_player.instance{}",
            std::process::id()
        ))?
        .build()?;
    while rx.recv().is_ok() {
        let current = state.lock().unwrap().clone();
        let before = previous.transport;
        let now = current.transport;
        let mut props = Properties::new();
        if previous.track.serial != current.track.serial {
            props.insert("Metadata", Value::from(metadata(&current.track)));
        } else if before.seek_serial != now.seek_serial {
            bus.emit_signal(None::<&str>, PATH, PLAYER, "Seeked", &(current.position,))?;
        }
        if before.status != now.status {
            props.insert("PlaybackStatus", now.status.into());
        }
        if before.volume != now.volume {
            props.insert("Volume", (f64::from(now.volume) / 100.).into());
        }
        if before.speed != now.speed {
            props.insert("Rate", now.speed.factor().into());
        }
        if before.shuffle != now.shuffle {
            props.insert("Shuffle", now.shuffle.into());
        }
        if before.repeat != now.repeat {
            props.insert("LoopStatus", loop_status(now.repeat).into());
        }
        if before.previous != now.previous {
            props.insert("CanGoPrevious", now.previous.into());
        }
        if before.next != now.next {
            props.insert("CanGoNext", now.next.into());
        }
        if before.seekable != now.seekable {
            props.insert("CanSeek", now.seekable.into());
        }
        if !props.is_empty() {
            bus.emit_signal(
                None::<&str>,
                PATH,
                "org.freedesktop.DBus.Properties",
                "PropertiesChanged",
                &(PLAYER, props, Vec::<String>::new()),
            )?;
        }
        previous = current;
    }
    Ok(())
}
