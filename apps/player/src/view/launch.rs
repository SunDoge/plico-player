//! Route external file opens through the same queue and consent flow as the picker.
use super::*;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub(crate) use linux::Launcher;
#[cfg(target_os = "macos")]
mod finder;
#[cfg(target_os = "macos")]
pub(crate) use finder::Launcher;

struct Request {
    files: Vec<PathBuf>,
    append: bool,
}

impl PlayerView {
    pub(crate) fn with_launcher(mut self, launcher: Option<Launcher>, append: bool) -> Self {
        self.launcher = launcher;
        if append && self.list.files.is_empty() {
            self.choose_file(Picker::Append);
        }
        self
    }

    pub(super) fn poll_launches(&mut self) {
        let Some(launcher) = &self.launcher else {
            return;
        };
        if self.initial_open
            || self.queue_task.is_some()
            || self.list_review.is_some()
            || self.chooser.is_some()
        {
            return;
        }
        let Ok(request) = launcher.receive.try_recv() else {
            return;
        };
        self.open_request(request);
        // Continue the batch on the next tick so playlist imports and
        // consent dialogs serialize with following requests.
        if let Some(wake) = &self.wake {
            wake();
        }
    }

    fn open_request(&mut self, request: Request) {
        self.effects
            .push(EffectPayload::window(WindowCommand::Show));
        if !request.files.is_empty() {
            let append = request.append
                || (self.settings.append_external
                    && self.playback.as_ref().is_some_and(|player| {
                        player
                            .inspect_snapshot(|s| !matches!(s.state, State::Ended | State::Failed))
                    }));
            self.accept_files(request.files, append);
        } else if request.append {
            self.choose_file(Picker::Append);
        }
        self.refresh = true;
    }
}

#[cfg(test)]
mod tests;
