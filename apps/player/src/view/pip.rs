//! Both windows live on the same event loop. The main view owns playback and
//! publishes the latest frame only. A mini window never keeps the player alive.
use super::*;
use plico_desktop::{
    FrameSourceFactory, WakeCallback, WindowLevel, WindowOptions, WindowResourceKey,
};
use plico_platform::effect::WindowCreateRequest;
use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};

#[derive(Default)]
pub(super) struct Link {
    shared: Rc<RefCell<Shared>>,
    pending: Option<EffectId>,
}

#[derive(Default)]
struct Shared {
    epoch: u64,
    input: gestures::InputConfig,
    picture: Option<[u32; 2]>,
    glass: bool,
    keymap: shortcuts::Keymap,
    window: Option<WindowResourceKey>,
    wake: Option<WakeCallback>,
    state: Snapshot,
    danmaku: danmaku::Display,
    style: tracks::Styles,
    dirty: bool,
    closed: bool,
    commands: Vec<Command>,
    #[cfg(target_os = "linux")]
    device: Option<wgpu::Device>,
}

#[derive(Clone, Copy)]
enum Command {
    Toggle,
    Return,
    Shortcut(shortcuts::Command, Duration),
    Volume(i16),
    Seek(u64, Duration),
    Navigate(Navigation),
    #[cfg(target_os = "linux")]
    Incompatible,
}

impl Link {
    #[cfg(test)]
    pub(super) fn test_state(&self) -> State {
        self.shared.borrow().state.state
    }

    #[cfg(test)]
    pub(super) fn has_primary_overlay(&self) -> bool {
        let shared = self.shared.borrow();
        let sub = &shared.state.primary;
        sub.caption.is_some() || sub.styled.is_some()
    }

    pub(super) fn active(&self) -> bool {
        self.shared.borrow().window.is_some()
    }
    pub(super) fn wake(&self) {
        if let Some(wake) = &self.shared.borrow().wake {
            wake();
        }
    }
}

// Ignore adaptive resolution switches and one-pixel rounding differences.
fn aspect_changed([w, h]: [u32; 2], [nw, nh]: [u32; 2]) -> bool {
    let a = u64::from(w) * u64::from(nh);
    let b = u64::from(nw) * u64::from(h);
    a.abs_diff(b) > u64::from(w.max(h).max(nw).max(nh))
}

#[test]
fn adaptive_resolution_changes_keep_the_manual_window_size() {
    assert!(!aspect_changed([1920, 1080], [1280, 720]));
    assert!(!aspect_changed([1920, 1080], [854, 480]));
    assert!(aspect_changed([1920, 1080], [1440, 1080]));
}

impl PlayerView {
    pub(crate) fn pip_factory(
        &self,
        clock: std::sync::Arc<dyn plico::Clock>,
    ) -> FrameSourceFactory {
        let link = Rc::downgrade(&self.pip.shared);
        Rc::new(move |key, _| {
            let shared = link.upgrade().ok_or("Player closed")?;
            shared.borrow_mut().window = Some(key);
            let mini = Mini {
                key,
                link: link.clone(),
                pending: None,
                effects: Default::default(),
                #[cfg(target_os = "linux")]
                device: None,
            };
            Ok(Box::new(plico_tree::TreeSource::with_clock(
                mini,
                clock.clone(),
            )))
        })
    }

    pub(super) fn close_pip(&mut self) {
        if let Some(id) = self.pip.shared.borrow().window {
            self.effects.push(EffectPayload::WindowControl {
                window_id: Some(id),
                command: WindowCommand::Close,
            });
        }
    }

    pub(super) fn toggle_pip(&mut self) -> bool {
        if self.pip.pending.is_some() {
            return true;
        }
        if self.pip.active() {
            self.close_pip();
            return true;
        }
        let Some(state) = self.visible_snapshot() else {
            return false;
        };
        let Some(frame) = &state.frame else {
            return false;
        };
        let [w, h] = sizing::mini_size(frame.dimensions(), 480, None);
        if self.fullscreen {
            self.apply(Action::Fullscreen);
        }
        self.publish(state);
        let options = WindowOptions::new()
            .title("Plico Player — Mini")
            .initial_inner_size(w, h)
            .min_inner_size(240, 135)
            .window_level(WindowLevel::AlwaysOnTop);
        self.pip.pending = Some(
            self.effects
                .push(EffectPayload::WindowCreate(WindowCreateRequest { options })),
        );
        true
    }

    fn publish(&self, state: Snapshot) {
        let mut shared = self.pip.shared.borrow_mut();
        shared.epoch = self.input_epoch;
        shared.input = (&self.settings).into();
        shared.glass = self.settings.glass_controls;
        if let Some(frame) = &state.frame {
            let size = frame.dimensions();
            if let Some(previous) = shared.picture.replace(size)
                && let Some(key) = shared.window
                && aspect_changed(previous, size)
            {
                self.sizing.refit_mini(key, size);
                if let Some(wake) = &self.wake {
                    wake();
                }
            }
        }
        shared.state = state;
        shared.keymap = self.keymap.clone();
        shared.danmaku = self.danmaku.display.clone();
        shared.style = self.settings.caption_style;
        shared.wake = self.wake.clone();
        #[cfg(target_os = "linux")]
        {
            shared.device = self.gpu.as_ref().map(|gpu| gpu.device.clone());
        }
        shared.dirty = true;
    }

    pub(super) fn sync_pip(&mut self) {
        match self.visible_snapshot() {
            Some(state) if !state.music() && state.state != State::Failed => self.publish(state),
            _ => self.close_pip(),
        }
    }

    pub(super) fn complete_pip(&mut self, completion: &EffectCompletion) -> bool {
        if self.pip.pending != Some(completion.id) {
            return false;
        }
        self.pip.pending = None;
        self.refresh = true;
        if let EffectResult::Error { message, .. } = &completion.result {
            *self.pip.shared.borrow_mut() = Shared::default();
            self.load_error = Some(message.clone());
        }
        true
    }

    pub(super) fn poll_pip(&mut self) {
        let commands = {
            let mut shared = self.pip.shared.borrow_mut();
            self.refresh |= std::mem::take(&mut shared.closed);
            std::mem::take(&mut shared.commands)
        };
        for cmd in commands {
            match cmd {
                Command::Return => {
                    self.effects.push(EffectPayload::WindowControl {
                        window_id: Some(plico_desktop::initial_window_resource_key(0)),
                        command: WindowCommand::Show,
                    });
                    self.close_pip();
                }
                #[cfg(target_os = "linux")]
                Command::Incompatible => {
                    self.load_error = Some("Mini window uses a different graphics device.".into());
                    self.close_pip();
                }
                Command::Toggle => {
                    self.apply(Action::Toggle);
                }
                Command::Shortcut(command, now) => {
                    self.run_shortcut(command, now);
                }
                Command::Navigate(delta) => {
                    self.apply(Action::Navigate(delta));
                }
                Command::Seek(epoch, position) => {
                    if self.input_epoch == epoch
                        && let Some(player) = &self.playback
                    {
                        self.transcript.cancel_step();
                        self.seek_preview = None;
                        player.seek(position);
                    }
                }
                Command::Volume(delta) => {
                    self.apply(Action::Volume(self.settings.volume.adjusted(delta)));
                }
            }
            self.refresh = true;
        }
    }
}

struct Mini {
    key: WindowResourceKey,
    link: Weak<RefCell<Shared>>,
    effects: EffectQueue,
    pending: Option<Command>,
    #[cfg(target_os = "linux")]
    device: Option<wgpu::Device>,
}

impl Drop for Mini {
    fn drop(&mut self) {
        if let Some(link) = self.link.upgrade() {
            let mut shared = link.borrow_mut();
            if shared.window == Some(self.key) {
                shared.window = None;
                shared.closed = true;
                shared.state = Snapshot::default();
                #[cfg(target_os = "linux")]
                {
                    shared.device = None;
                }
                if let Some(wake) = shared.wake.take() {
                    wake();
                }
            }
        }
    }
}

impl Mini {
    fn send(&self, cmd: Command) {
        if let Some(link) = self.link.upgrade() {
            let mut shared = link.borrow_mut();
            shared.commands.push(cmd);
            if let Some(wake) = &shared.wake {
                wake();
            }
        }
    }
}

impl TreeView for Mini {
    fn theme(&self) -> Theme {
        Theme::dark()
    }
    #[cfg(target_os = "linux")]
    fn set_gpu_context(&mut self, context: Option<&plico_renderer::source::GpuContext>) {
        self.device = context
            .and_then(|ctx| ctx.downcast_ref::<plico_wgpu::ExternalGpuContext>())
            .map(|gpu| gpu.device.clone());
    }

    fn poll_updates(&mut self) -> bool {
        let Some(link) = self.link.upgrade() else {
            self.effects
                .push(EffectPayload::window(WindowCommand::Close));
            return true;
        };
        std::mem::take(&mut link.borrow_mut().dirty)
    }

    fn take_effect(&mut self) -> Option<EffectRequest> {
        self.effects.pop()
    }

    fn on_unhandled_key(&mut self, key: &KeyEvent, now: Duration) -> bool {
        use super::shortcuts::Command as Key;
        let Some(link) = self.link.upgrade() else {
            return false;
        };
        let command = link.borrow().keymap.lookup(key);
        self.send(match command {
            Some(Key::Close | Key::Pip) => Command::Return,
            Some(Key::Toggle) => Command::Toggle,
            Some(
                cmd @ (Key::SetPlaying(_)
                | Key::Stop
                | Key::Mute
                | Key::ToggleSubtitles
                | Key::ToggleDanmaku
                | Key::Rotate
                | Key::Frame(_)
                | Key::Skip(_)
                | Key::Seek(_)
                | Key::Chapter(_)
                | Key::Volume(_)),
            ) => Command::Shortcut(cmd, now),
            _ => return false,
        });
        true
    }
    fn commit_declaration(&mut self) -> bool {
        if let Some(cmd) = self.pending.take() {
            self.send(cmd);
        }
        false
    }
    fn discard_declaration(&mut self) {
        self.pending = None;
    }

    #[component]
    fn show(&mut self, ui: &mut Ui<'_>) {
        let Some(link) = self.link.upgrade() else {
            return;
        };
        let shared = link.borrow();
        let state = &shared.state;
        #[cfg(target_os = "linux")]
        if matches!(state.frame, Some(Picture::External(_))) && self.device != shared.device {
            self.pending = Some(Command::Incompatible);
            return;
        }
        column()
            .size_full()
            .clip(true)
            .background(Color::Literal(0))
            .show(ui, |ui| {
                if let Some(frame) = &state.frame {
                    picture(ui, state, frame, shared.style, false, &shared.danmaku);
                }
                let input = ui.keyed(shared.epoch, |ui| {
                    gestures::region(
                        ui,
                        true,
                        state,
                        false,
                        shared.input,
                        gestures::Stage::Pip,
                        shared.glass,
                    )
                });
                if input.fullscreen {
                    self.pending = Some(Command::Return);
                } else if input.toggle {
                    self.pending = Some(Command::Toggle);
                } else if let Some(delta) = input.navigation {
                    self.pending = Some(Command::Navigate(delta));
                } else if let Some(position) = input.seek {
                    self.pending = Some(Command::Seek(shared.epoch, position));
                } else if input.volume != 0 {
                    self.pending = Some(Command::Volume(input.volume));
                }
                if input.hold || ui.now() < input.reveal_until {
                    // Keep the controls stable between cues, clear of both subtitle lanes.
                    let anchor = column().absolute(0., 0.).size_full();
                    let anchor = if state.secondary.track.is_some() {
                        anchor.align(Align::Center).justify(Justify::Center)
                    } else {
                        anchor.align(Align::Start).padding(8.)
                    };
                    anchor.show(ui, |ui| {
                        row()
                            .align(Align::Center)
                            .gap(6.)
                            .padding(4.)
                            .show(ui, |ui| {
                                controls::control_surface(ui, 14., shared.glass);
                                if state.buffering {
                                    spinner(ui, 16.);
                                } else if button(if state.wants_playback {
                                    "Pause"
                                } else {
                                    "Play"
                                })
                                .show(ui)
                                .clicked()
                                {
                                    self.pending = Some(Command::Toggle);
                                }
                                if button("Return").show(ui).clicked() {
                                    self.pending = Some(Command::Return);
                                }
                                text(clock_text(state.position)).font_size(12.).show(ui);
                            });
                    });
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use plico_desktop::initial_window_resource_key;

    #[test]
    fn mini_forwards_pinch_and_uses_main_window_scroll_preferences() {
        use plico_renderer::{
            GestureEvent, GesturePhase, Point, PointerEvent, PointerPhase, UiEvent, WheelDeltaMode,
            WheelEvent,
        };
        let mut view = PlayerView::default();
        view.settings.vertical_wheel = gestures::WheelAction::Zoom;
        view.publish(Snapshot {
            frame: Some(Picture::Bitmap(
                plico::Bitmap::from_rgba(2, 1, vec![255; 8]).unwrap(),
            )),
            ..Default::default()
        });
        let mini = Mini {
            key: initial_window_resource_key(1),
            link: Rc::downgrade(&view.pip.shared),
            effects: Default::default(),
            pending: None,
            #[cfg(target_os = "linux")]
            device: None,
        };
        let mut app =
            plico_tree::TreeTester::with_viewport(mini, plico_tree::Size::new(480., 240.));
        app.frame();
        let position = Point { x: 360., y: 120. };
        app.source.dispatch(
            &mut app.text,
            UiEvent::Pointer(PointerEvent {
                position,
                phase: PointerPhase::Move,
                button: None,
                buttons: 0,
                modifiers: Modifiers::empty(),
                properties: Default::default(),
            }),
        );
        app.frame();
        app.source.dispatch(
            &mut app.text,
            UiEvent::Gesture(GestureEvent::Pinch {
                position: None,
                delta: 0.5,
                phase: GesturePhase::Started,
            }),
        );
        app.frame();
        app.source.dispatch(
            &mut app.text,
            UiEvent::Wheel(WheelEvent {
                position,
                delta_x: 0.,
                delta_y: -40.,
                delta_mode: WheelDeltaMode::Pixel,
                phase: GesturePhase::Started,
                modifiers: Modifiers::empty(),
            }),
        );
        app.frame();
        let shared = view.pip.shared.borrow();
        let [Command::Navigate(pinch), Command::Navigate(wheel)] = shared.commands.as_slice()
        else {
            panic!("expected pinch and wheel navigation")
        };
        assert_eq!(pinch.target, Some(150));
        assert_eq!(pinch.anchor, [0.25, 0.]);
        assert_eq!(wheel.steps, 1);
        assert_eq!(wheel.anchor, pinch.anchor);
    }

    #[test]
    fn mini_closes_independently_and_does_not_keep_the_host_alive() {
        let mut view = PlayerView::default();
        assert!(!view.toggle_pip());
        assert!(view.take_effect().is_none());
        let factory = view.pip_factory(std::sync::Arc::new(plico::SystemClock::default()));
        let key = initial_window_resource_key(1);
        let options = WindowOptions::new();
        let mini = factory(key, &options).unwrap();
        assert!(view.pip.active());
        view.close_pip();
        assert!(matches!(view.take_effect().unwrap().payload,
            EffectPayload::WindowControl {window_id: Some(target),command: WindowCommand::Close} if target == key));
        drop(mini);
        assert!(!view.pip.active());
        assert!(view.poll_updates());
        assert!(!view.poll_updates());
        drop(view);
        assert!(factory(key, &options).is_err());
    }

    #[test]
    fn return_restores_the_main_window_before_closing_the_mini() {
        let mut view = PlayerView::default();
        let mini_key = initial_window_resource_key(1);
        let _mini = view.pip_factory(std::sync::Arc::new(plico::SystemClock::default()))(
            mini_key,
            &WindowOptions::new(),
        )
        .unwrap();
        view.pip.shared.borrow_mut().commands.push(Command::Return);
        view.poll_pip();
        for (id, cmd) in [
            (initial_window_resource_key(0), WindowCommand::Show),
            (mini_key, WindowCommand::Close),
        ] {
            assert!(matches!(view.take_effect().unwrap().payload,
                EffectPayload::WindowControl {window_id: Some(target), command} if target == id && command == cmd));
        }
    }
}
