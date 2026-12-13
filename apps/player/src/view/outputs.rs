use super::*;
use crate::audio::Devices;
use plico_platform::preferences::Preferences;
use std::sync::mpsc;

const STARTUP: &str = "startup-output-v1";

#[derive(Default)]
pub(super) struct Outputs {
    startup: crate::audio::OutputId,
    save_error: Option<String>,
    devices: Devices,
    pending: Option<mpsc::Receiver<Result<Devices, String>>>,
    error: Option<String>,
}

impl Outputs {
    pub fn load_startup(&mut self, store: &Preferences) -> crate::audio::OutputId {
        self.startup = store
            .get::<String>(STARTUP)
            .filter(|value| value.len() <= 4096 && !value.contains(char::is_control))
            .and_then(|value| value.parse::<cpal::DeviceId>().ok())
            .filter(|id| !id.id().is_empty())
            .map(std::sync::Arc::new);
        self.startup.clone()
    }

    // Only the explicit pin action changes startup routing. A temporary
    // switch (including recovery from a disconnected device) must not.
    pub fn set_startup(&mut self, store: &Preferences, id: crate::audio::OutputId) {
        let result = match &id {
            Some(device) => store.set(STARTUP, &device.to_string()),
            None => store.delete(STARTUP),
        };
        match result {
            Ok(()) => {
                self.startup = id;
                self.save_error = None;
            }
            Err(error) => self.save_error = Some(error.to_string()),
        }
    }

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
        if let Some(startup) = &self.startup {
            let name = self
                .devices
                .iter()
                .find(|(id, _)| id == startup)
                .map_or(startup.id(), |(_, name)| name.as_str());
            text(format!("On startup · {name}"))
                .color(Color::Muted)
                .wrap(true)
                .show(ui);
            if button("Reset startup output").ghost().show(ui).clicked() {
                action = Some(Action::StartupOutput(None));
            }
        }
        if !state.disconnected
            && state.audio.is_some()
            && state.output.is_some()
            && state.output != self.startup
            && button("Use this output on startup")
                .ghost()
                .show(ui)
                .clicked()
        {
            action = Some(Action::StartupOutput(state.output.clone()));
        }
        if let Some(error) = &self.save_error {
            text(error.as_str()).wrap(true).show(ui);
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

#[test]
fn startup_device_round_trips_without_opening_the_audio_host() {
    use plico_platform::app_dirs::AppDirectories;
    let root = tempfile::tempdir().unwrap();
    let dirs = AppDirectories::isolated(root.path(), root.path());
    let store = Preferences::new(&dirs);
    let mut outputs = Outputs::default();
    let host = cpal::ALL_HOSTS[0];
    let id = Some(std::sync::Arc::new(cpal::DeviceId::new(
        host,
        "endpoint:1,2",
    )));
    outputs.set_startup(&store, id.clone());
    assert_eq!(
        Outputs::default().load_startup(&Preferences::new(&dirs)),
        id
    );
    outputs.set_startup(&store, None);
    assert!(store.get::<String>(STARTUP).is_none());
    for invalid in [
        "bad id".to_string(),
        format!("{host}:"),
        format!("{host}:broken\0name"),
    ] {
        store.set(STARTUP, &invalid).unwrap();
        assert!(outputs.load_startup(&store).is_none());
    }
}

#[test]
fn startup_controls_pin_the_active_output_and_allow_reset_while_offline() {
    struct Harness(Outputs, Snapshot);
    impl TreeView for Harness {
        #[component]
        fn show(&mut self, ui: &mut Ui<'_>) {
            column().width(256.).show(ui, |ui| {
                if let Some(Action::StartupOutput(id)) = self.0.show(ui, &self.1, 240.) {
                    self.0.startup = id;
                    ui.request_rebuild();
                }
            });
        }
    }
    let device = std::sync::Arc::new(cpal::DeviceId::new(cpal::ALL_HOSTS[0], "device1"));
    let outputs = Outputs {
        devices: vec![(device.clone(), "Studio headphones".into())],
        ..Default::default()
    };
    let state = Snapshot {
        output: Some(device.clone()),
        audio: Some(0),
        ..Default::default()
    };
    let mut app = plico_tree::TreeTester::with_viewport(
        Harness(outputs, state),
        plico_tree::Size::new(272., 440.),
    );
    let pin = "Use this output on startup";
    app.click(pin);
    assert!(app.has_text("On startup · Studio headphones"));
    assert_eq!(app.view().0.startup.as_ref(), Some(&device));
    app.view_mut().1.disconnected = true;
    app.view_mut().0.devices.clear();
    app.source.request_rebuild();
    app.frame();
    assert!(app.has_text("On startup · device1"));
    app.click("Reset startup output");
    assert!(app.view().0.startup.is_none());
    assert_eq!(app.view().1.output.as_ref(), Some(&device));
    assert!(app.find(pin).is_none());
    assert!(app.find("Reconnect").is_some());
}
