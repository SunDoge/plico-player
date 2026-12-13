use plico_platform::preferences::Preferences;
use std::{sync::mpsc, thread::JoinHandle, time::Duration};

pub(crate) struct Writer<T>(Option<(mpsc::Sender<T>, JoinHandle<()>)>);

impl<T: serde::Serialize + Send + 'static> Writer<T> {
    pub fn new(store: Preferences, key: &'static str, debounce: Duration) -> Option<Self> {
        let (tx, rx) = mpsc::channel::<T>();
        let worker = std::thread::Builder::new()
            .name(format!("player-{key}"))
            .spawn(move || {
                while let Ok(mut latest) = rx.recv() {
                    // Closing the sender flushes pending slider changes immediately.
                    while let Ok(next) = rx.recv_timeout(debounce) {
                        latest = next;
                    }
                    if let Err(error) = store.set(key, &latest) {
                        eprintln!("Could not save {key}: {error}");
                    }
                }
            })
            .map_err(|error| eprintln!("Could not start {key} writer: {error}"))
            .ok()?;
        Some(Self(Some((tx, worker))))
    }

    pub fn save(&self, value: T) {
        if let Some((tx, _)) = &self.0 {
            let _ = tx.send(value);
        }
    }
}

impl<T> Drop for Writer<T> {
    fn drop(&mut self) {
        if let Some((tx, worker)) = self.0.take() {
            drop(tx);
            let _ = worker.join();
        }
    }
}
