use super::*;
use crate::audio::Devices;
use std::sync::mpsc;

#[derive(Default)]
pub(super) struct Outputs {
    devices: Devices,
    pending: Option<mpsc::Receiver<Result<Devices, String>>>,
    error: Option<String>,
}

impl Outputs {
    pub fn refresh(&mut self, wake: Option<plico_desktop::WakeCallback>) {
        if self.pending.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        match std::thread::Builder::new()
            .name("audio-devices".into())
            .spawn(move || {
                let _ = tx.send(crate::audio::output_devices());
                if let Some(wake) = wake {
                    wake();
                }
            }) {
            Ok(_) => self.pending = Some(rx),
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    pub fn poll(&mut self) -> bool {
        let Some(rx) = &self.pending else {
            return false;
        };
        self.error = match rx.try_recv() {
            Ok(Ok(devices)) => {
                self.devices = devices;
                None
            }
            Ok(Err(e)) => Some(e),
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(_) => Some("Could not list audio devices".into()),
        };
        self.pending = None;
        true
    }

    #[component]
    pub fn show(&self, ui: &mut Ui<'_>, state: &Snapshot, width: f32) -> Option<Action> {
        let mut action = None;
        row().width_full().align(Align::Center).show(ui, |ui| {
            text("Output device").weight(600).grow(1.).show(ui);
            if button("Refresh")
                .ghost()
                .disabled(self.pending.is_some())
                .show(ui)
                .clicked()
            {
                action = Some(Action::RefreshOutputs);
            }
        });
        let mut options = vec![(0, "System default")];
        options.extend(
            self.devices
                .iter()
                .enumerate()
                .map(|(i, (_, name))| (i + 1, name.as_str())),
        );
        let mut selected = match &state.output {
            None => 0,
            Some(id) => self.devices.iter().position(|(d, _)| d == id).map_or_else(
                || {
                    options.push((usize::MAX, "Unavailable device"));
                    usize::MAX
                },
                |i| i + 1,
            ),
        };
        if choice(ui, "Output device", &mut selected, &options, width) && selected != usize::MAX {
            let id = selected.checked_sub(1).map(|i| self.devices[i].0.clone());
            action = Some(Action::Output(id));
        }
        if let Some(error) = &self.error {
            text(error.as_str()).show(ui);
        }
        if state.disconnected && button("Reconnect").ghost().show(ui).clicked() {
            action = Some(Action::Output(state.output.clone()));
        }
        action
    }
}
