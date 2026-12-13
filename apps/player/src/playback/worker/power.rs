//! One asynchronous client per playback session. Desktop IPC stays off
//! the audio and decoding thread. The last requested state wins.
use crate::playback::KeepAwake;
use std::sync::mpsc;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux::Lease;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos::Lease;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Demand {
    #[default]
    Idle,
    Audio,
    Video,
}

#[derive(Default)]
pub(super) struct PlaybackPower {
    active: Demand,
    sender: Option<mpsc::Sender<Demand>>,
}

impl PlaybackPower {
    pub(super) fn update(&mut self, mode: KeepAwake, playing: bool, video: bool) {
        let demand = match (mode, playing, video) {
            (KeepAwake::Never, _, _) | (_, false, _) | (KeepAwake::Video, _, false) => Demand::Idle,
            (_, true, false) => Demand::Audio,
            (_, true, true) => Demand::Video,
        };
        if self.active == demand {
            return;
        }
        self.active = demand;
        if self.sender.is_none() {
            let (tx, rx) = mpsc::channel();
            if std::thread::Builder::new()
                .name("playback-power".into())
                .spawn(move || run(rx))
                .is_ok()
            {
                self.sender = Some(tx);
            }
        }
        if let Some(sender) = &self.sender {
            let _ = sender.send(demand);
        }
    }
}

fn run(rx: mpsc::Receiver<Demand>) {
    let mut current = Demand::Idle;
    let mut lease = None;
    while let Ok(mut demand) = rx.recv() {
        // Collapse toggles queued during a slow desktop call.
        for next in rx.try_iter() {
            demand = next;
        }
        if current == demand {
            continue;
        }
        current = demand;
        drop(lease.take());
        if demand != Demand::Idle {
            lease = Lease::acquire(demand == Demand::Video).ok();
        }
    }
    // Disconnect on stop, decoder failure or file switch releases the lease.
}

#[cfg(all(test, target_os = "linux"))]
mod tests;
