//! Desktop media controls. Only plain playback data crosses the bus boundary.
//! The player owns the session, so PiP never registers a second player.
use super::*;
use playlist::Repeat;
use std::sync::{Arc, Mutex, mpsc};
use zbus::zvariant::OwnedObjectPath;

mod bus;

#[derive(Default)]
pub(super) struct Session {
    serial: u64,
    link: Option<Link>,
}

impl Session {
    pub(super) fn new_track(&mut self) {
        self.serial = self.serial.wrapping_add(1);
    }
}

struct Link {
    commands: mpsc::Receiver<Command>,
    state: Arc<Mutex<Status>>,
    notify: mpsc::SyncSender<()>,
}

enum Command {
    Window(WindowCommand),
    Skip(bool),
    Play(bool),
    Toggle,
    Stop,
    Seek(i64),
    SetPosition(OwnedObjectPath, i64),
    Volume(u8),
    Rate(Speed),
    Repeat(Repeat),
    Shuffle(bool),
}

struct Track {
    serial: u64,
    id: OwnedObjectPath,
    title: String,
    artist: Option<String>,
    album: Option<String>,
    artwork: Option<Arc<[u8]>>,
    cover_file: std::sync::OnceLock<Option<tempfile::TempPath>>,
    duration: Option<Duration>,
}

impl Track {
    // Only the bus thread or a D-Bus property request creates the private
    // file. Its URL stays valid for this track, including while paused.
    fn art_url(&self) -> Option<String> {
        use std::io::Write;
        let bytes = self.artwork.as_ref()?;
        let file = self
            .cover_file
            .get_or_init(|| {
                let mut file = tempfile::Builder::new().suffix(".png").tempfile().ok()?;
                file.write_all(bytes).ok()?;
                Some(file.into_temp_path())
            })
            .as_ref()?;
        url::Url::from_file_path(file).ok().map(Into::into)
    }

    fn new(serial: u64, path: &std::path::Path, state: &Snapshot) -> Self {
        let title = crate::media::system_title(path, state.tracks.title.as_deref());
        Self {
            serial,
            id: OwnedObjectPath::try_from(format!("/org/mpris/MediaPlayer2/track/{serial}"))
                .unwrap(),
            title,
            artist: state.tracks.artist.clone(),
            album: state.tracks.album.clone(),
            artwork: state.tracks.artwork.clone(),
            cover_file: Default::default(),
            duration: state.duration,
        }
    }
}

#[derive(Clone)]
struct Status {
    track: Arc<Track>,
    transport: Transport,
    position: i64,
}

#[derive(PartialEq, Clone, Copy)]
struct Transport {
    status: &'static str,
    previous: bool,
    next: bool,
    seekable: bool,
    seek_serial: u64,
    speed: Speed,
    volume: u8,
    repeat: Repeat,
    shuffle: bool,
}

fn micros(time: Duration) -> i64 {
    time.as_micros().min(i64::MAX as u128) as i64
}

impl PlayerView {
    pub(super) fn sync_media_session(&mut self) {
        let (Some(playback), Some(path), Some(wake)) = (&self.playback, &self.path, &self.wake)
        else {
            self.media_session.link = None;
            return;
        };
        let state = playback.snapshot();
        let status = match state.state {
            State::Loading => return,
            State::Failed => {
                self.media_session.link = None;
                return;
            }
            State::Playing => "Playing",
            State::Paused if state.stopped => "Stopped",
            State::Paused => "Paused",
            State::Ended => "Stopped",
        };
        let transport = Transport {
            status,
            previous: self.list.can_step(false),
            next: self.list.can_step(true),
            seekable: state.seekable,
            seek_serial: state.seek_serial,
            speed: state.speed,
            volume: self.settings.volume.level(),
            repeat: self.list.repeat,
            shuffle: self.list.shuffled(),
        };
        let serial = self.media_session.serial;
        let position = micros(state.position);
        if let Some(link) = &self.media_session.link {
            let mut current = link.state.lock().unwrap();
            current.position = position;
            if current.track.serial != serial {
                current.track = Arc::new(Track::new(serial, path, &state));
            } else if current.transport == transport {
                return;
            }
            current.transport = transport;
            drop(current);
            let _ = link.notify.try_send(());
        } else {
            let initial = Status {
                track: Arc::new(Track::new(serial, path, &state)),
                transport,
                position,
            };
            self.media_session.link = Some(bus::start(initial, wake.clone()));
        }
    }

    pub(super) fn poll_media_keys(&mut self) {
        for _ in 0..32 {
            let Some(link) = &self.media_session.link else {
                break;
            };
            let Ok(command) = link.commands.try_recv() else {
                break;
            };
            let Some(player) = &self.playback else { break };
            self.refresh = true;
            let action = match command {
                Command::Window(command) => {
                    self.effects.push(EffectPayload::window(command));
                    continue;
                }
                Command::Play(playing) => Action::SetPlaying(playing),
                Command::Stop => Action::Stop,
                Command::Toggle => Action::Toggle,
                Command::Volume(volume) => Action::Volume(volume),
                Command::Rate(speed) => Action::Speed(speed),
                Command::Repeat(repeat) => {
                    self.list.repeat = repeat;
                    continue;
                }
                Command::Shuffle(shuffle) => {
                    if self.list.shuffled() == shuffle {
                        continue;
                    }
                    Action::Shuffle
                }
                Command::Skip(next) => Action::Skip(next),
                Command::SetPosition(id, pos) => {
                    let state = player.snapshot();
                    let track = link.state.lock().unwrap().track.clone();
                    if track.serial == self.media_session.serial
                        && id == track.id
                        && state.seekable
                        && pos >= 0
                        && state.duration.is_none_or(|d| pos <= micros(d))
                    {
                        player.seek(Duration::from_micros(pos as u64));
                    }
                    continue;
                }
                Command::Seek(offset) => {
                    let state = player.snapshot();
                    if !state.seekable {
                        continue;
                    }
                    let pos = micros(state.position).saturating_add(offset).max(0);
                    if state.duration.is_some_and(|d| pos > micros(d)) {
                        Action::Skip(true)
                    } else {
                        player.seek(Duration::from_micros(pos as u64));
                        continue;
                    }
                }
            };
            self.apply(action);
        }
    }
}
