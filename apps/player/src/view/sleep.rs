//! One-shot playback timer. It belongs to the window, not a decoder session.
use super::*;
use std::{sync::mpsc, time::Instant};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(super) enum Mode {
    #[default]
    Off,
    End,
    Minutes(u8),
}

pub(super) const OPTIONS: &[(Mode, &str)] = &[
    (Mode::Off, "Off"),
    (Mode::End, "At end of item"),
    (Mode::Minutes(15), "15 minutes"),
    (Mode::Minutes(30), "30 minutes"),
    (Mode::Minutes(45), "45 minutes"),
    (Mode::Minutes(60), "1 hour"),
    (Mode::Minutes(90), "1 hour 30 minutes"),
];

#[derive(Default)]
pub(super) struct Timer {
    pub mode: Mode,
    deadline: Option<Instant>,
    // Dropping this sender cancels the one pending wakeup on reset or exit.
    _cancel: Option<mpsc::Sender<()>>,
}

impl Timer {
    fn start(mode: Mode, wake: Option<plico_desktop::WakeCallback>) -> std::io::Result<Self> {
        let Mode::Minutes(minutes) = mode else {
            return Ok(Self {
                mode,
                ..Default::default()
            });
        };
        Self::after(mode, Duration::from_secs(u64::from(minutes) * 60), wake)
    }

    pub(super) fn after(
        mode: Mode,
        delay: Duration,
        wake: Option<plico_desktop::WakeCallback>,
    ) -> std::io::Result<Self> {
        let deadline = Instant::now() + delay;
        let (cancel, rx) = mpsc::channel();
        // A minimized, paused window may have no frame deadlines. Wake its
        // event loop independently and decide whether to pause on that thread.
        if let Some(wake) = wake {
            std::thread::Builder::new()
                .name("player-sleep".into())
                .spawn(move || {
                    if matches!(
                        rx.recv_timeout(deadline.saturating_duration_since(Instant::now())),
                        Err(mpsc::RecvTimeoutError::Timeout)
                    ) {
                        wake();
                    }
                })?;
        }
        Ok(Self {
            mode,
            deadline: Some(deadline),
            _cancel: Some(cancel),
        })
    }

    pub fn remaining(&self) -> Option<Duration> {
        self.deadline
            .map(|at| at.saturating_duration_since(Instant::now()))
    }
}

impl PlayerView {
    pub(super) fn set_timer(&mut self, mode: Mode) {
        match Timer::start(mode, self.wake.clone()) {
            Ok(timer) => self.sleep = timer,
            Err(e) => self.load_error = Some(format!("Cannot start sleep timer: {e}")),
        }
    }

    pub(super) fn poll_timer(&mut self) -> bool {
        if self.sleep.remaining() != Some(Duration::ZERO) {
            return false;
        }
        self.sleep = Timer::default();
        if let Some(player) = &self.playback {
            // An explicit pause also cancels automatic resume on unhide.
            player.set_playing(false);
            self.hold_end = true;
        }
        #[cfg(target_os = "linux")]
        if let Some((_, _, playing)) = &mut self.gpu_resume {
            *playing = false;
        }
        self.refresh = true;
        true
    }
}

#[test]
fn timer_wakes_idle_host_and_cancels_on_replacement() {
    use std::sync::Arc;
    let (tx, rx) = mpsc::channel();
    let wake: plico_desktop::WakeCallback = Arc::new(move || {
        let _ = tx.send(());
    });
    let original = Timer::start(Mode::Minutes(15), Some(wake.clone())).unwrap();
    assert!(original.remaining().unwrap() > Duration::from_secs(890));
    drop(original);
    let _next = Timer::after(Mode::Minutes(15), Duration::from_millis(10), Some(wake)).unwrap();
    rx.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(2)),
        Err(mpsc::RecvTimeoutError::Disconnected)
    );
}
