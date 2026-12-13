//! Local media actions. Never pass a stream URL to the file manager or
//! clipboard, including signed URLs displayed without their query strings.
use super::*;
use std::{path::Path, sync::mpsc};

pub(super) const REVEAL: &str = if cfg!(target_os = "macos") {
    "Show in Finder"
} else {
    "Show in folder"
};
pub(super) const COPY: &str = "Copy file path";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub(super) enum Operation {
    Reveal,
    Copy,
}

#[derive(Default)]
pub(super) struct Location {
    pending: Option<mpsc::Receiver<Result<(), String>>>,
    copy: Option<(EffectId, &'static str)>,
}

impl PlayerView {
    pub(super) fn current_local(&self) -> Option<&Path> {
        self.path.as_deref().filter(|p| !crate::media::is_url(p))
    }

    pub(super) fn file_action(&mut self, op: Operation, path: PathBuf) {
        if crate::media::is_url(&path) {
            return;
        }
        let Ok(path) = std::path::absolute(path) else {
            self.load_error = Some("Could not determine the file location".into());
            return;
        };
        match op {
            Operation::Copy => {
                let Ok(text) = path.into_os_string().into_string() else {
                    self.load_error = Some("This file path cannot be copied as text".into());
                    return;
                };
                self.copy_text(text, "Could not copy the file path");
            }
            Operation::Reveal => {
                if self.location.pending.is_some() {
                    return;
                }
                let (tx, rx) = mpsc::channel();
                let wake = self.wake.clone();
                // A network volume or desktop service can block. Never join
                // this independent OS request on the UI or shutdown path.
                let task = std::thread::Builder::new()
                    .name("player-reveal".into())
                    .spawn(move || {
                        let result = if path.is_file() {
                            opener::reveal(path).map_err(|e| format!("Could not show file: {e}"))
                        } else {
                            Err("The media file is no longer available".into())
                        };
                        if tx.send(result).is_ok()
                            && let Some(wake) = wake
                        {
                            wake();
                        }
                    });
                if task.is_ok() {
                    self.location.pending = Some(rx);
                } else {
                    self.load_error = Some("Could not start the file manager".into());
                }
            }
        }
    }

    pub(super) fn poll_location(&mut self) {
        let Some(rx) = &self.location.pending else {
            return;
        };
        match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return,
            Ok(Ok(())) => {}
            Ok(Err(message)) => self.load_error = Some(message),
            Err(_) => self.load_error = Some("File manager request interrupted".into()),
        }
        self.location.pending = None;
        self.refresh = true;
    }

    pub(super) fn copy_text(&mut self, text: String, error: &'static str) {
        let id = self.effects.push(EffectPayload::ClipboardWrite { text });
        self.location.copy = Some((id, error));
    }

    pub(super) fn complete_copy(&mut self, completion: &EffectCompletion) -> bool {
        let Some((id, error)) = self.location.copy else {
            return false;
        };
        if id != completion.id {
            return false;
        }
        self.location.copy = None;
        if !matches!(completion.result, EffectResult::Unit) {
            self.load_error = Some(error.into());
        }
        self.refresh = true;
        true
    }
}

#[cfg(test)]
mod tests;
