//! Now Playing follows the playback worker. PiP shares this media session.
use super::*;

#[cfg(target_os = "macos")]
mod apple;
#[cfg(target_os = "macos")]
pub(super) use apple::Session;

#[derive(Debug, Clone, Copy)]
enum Command {
    Playing(bool),
    Toggle,
    Stop,
    Skip(bool),
    Seek(f64),
}

impl Command {
    fn action(self, state: &Snapshot) -> Option<Action> {
        Some(match self {
            Self::Playing(on) => Action::SetPlaying(on),
            Self::Toggle => Action::Toggle,
            Self::Stop => Action::Stop,
            Self::Skip(next) => Action::Skip(next),
            Self::Seek(seconds) => {
                let position = Duration::try_from_secs_f64(seconds).ok()?;
                if !state.seekable || position > state.duration? {
                    return None;
                }
                Action::Seek {
                    position,
                    now: Duration::ZERO,
                }
            }
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Transport {
    playing: bool,
    stopped: bool,
    speed: f64,
    seek_serial: u64,
    previous: bool,
    next: bool,
    seekable: bool,
    duration: Option<Duration>,
}

impl Transport {
    fn new(state: &Snapshot, list: &playlist::Playlist, speed: Speed) -> Option<Self> {
        if matches!(state.state, State::Loading | State::Failed) {
            return None;
        }
        Some(Self {
            playing: state.state == State::Playing && !state.buffering,
            stopped: state.stopped || state.state == State::Ended,
            speed: speed.factor(),
            seek_serial: state.seek_serial,
            previous: list.can_step(false),
            next: list.can_step(true),
            seekable: state.seekable && state.duration.is_some_and(|d| !d.is_zero()),
            duration: state.duration,
        })
    }
}

#[cfg(target_os = "macos")]
impl PlayerView {
    pub(super) fn sync_media_session(&mut self) {
        let (Some(player), Some(path), Some(wake)) = (&self.playback, &self.path, &self.wake)
        else {
            self.media_session.new_track();
            return;
        };
        let state = player.snapshot();
        let Some(transport) = Transport::new(&state, &self.list, state.speed) else {
            self.media_session.new_track();
            return;
        };
        self.media_session.publish(path, &state, transport, wake);
    }

    pub(super) fn poll_media_keys(&mut self) {
        for _ in 0..32 {
            let Some(command) = self.media_session.next() else {
                break;
            };
            let Some(player) = &self.playback else { break };
            if let Some(action) = command.action(&player.snapshot()) {
                self.refresh = true;
                self.apply(action);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_controls_follow_queue_and_transport() {
        let mut list = playlist::Playlist::default();
        list.append(vec!["first.mp4".into(), "second.mp4".into()]);
        let mut state = Snapshot::default();
        assert!(Transport::new(&state, &list, Speed::NORMAL).is_none());
        state.state = State::Playing;
        state.seekable = true;
        let live = Transport::new(&state, &list, Speed::DOUBLE).unwrap();
        assert!(live.playing && live.next && !live.previous);
        assert_eq!(live.speed, 2.);
        assert!(!live.seekable);
        state.duration = Some(Duration::from_secs(30));
        state.buffering = true;
        let waiting = Transport::new(&state, &list, Speed::DOUBLE).unwrap();
        assert!(!waiting.playing && !waiting.stopped && waiting.seekable);
        state.buffering = false;
        state.state = State::Paused;
        list.current = 1;
        let paused = Transport::new(&state, &list, Speed::NORMAL).unwrap();
        assert!(!paused.next && paused.previous && !paused.playing);
        state.seek_serial += 1;
        assert_ne!(Transport::new(&state, &list, Speed::NORMAL), Some(paused));
        state.state = State::Ended;
        assert!(
            Transport::new(&state, &list, Speed::NORMAL)
                .unwrap()
                .stopped
        );
        state.state = State::Failed;
        assert!(Transport::new(&state, &list, Speed::NORMAL).is_none());
    }

    #[test]
    fn remote_commands_validate_system_scrubbing() {
        let mut state = Snapshot {
            state: State::Playing,
            seekable: true,
            ..Default::default()
        };
        assert!(Command::Seek(1.).action(&state).is_none());
        state.duration = Some(Duration::from_secs(15));
        for secs in [-0.1, f64::NAN, f64::INFINITY, 15.001] {
            assert!(Command::Seek(secs).action(&state).is_none());
        }
        assert!(
            matches!(Command::Seek(1.25).action(&state), Some(Action::Seek { position, .. }) if position == Duration::from_millis(1250))
        );
        state.seekable = false;
        assert!(Command::Seek(1.).action(&state).is_none());
        assert!(matches!(
            Command::Playing(false).action(&state),
            Some(Action::SetPlaying(false))
        ));
        assert!(matches!(
            Command::Toggle.action(&state),
            Some(Action::Toggle)
        ));
        assert!(matches!(
            Command::Skip(true).action(&state),
            Some(Action::Skip(true))
        ));
        assert!(matches!(Command::Stop.action(&state), Some(Action::Stop)));
    }
}
