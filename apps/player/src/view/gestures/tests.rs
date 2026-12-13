use super::*;
use plico_renderer::{GesturePhase, PointerProperties, WheelDeltaMode, WheelEvent};
use plico_tree::TreeTester;

#[derive(Default)]
struct Harness {
    player: PlayerView,
    state: Snapshot,
    toggles: usize,
    seeks: Vec<Duration>,
    fullscreen: usize,
}

impl TreeView for Harness {
    #[component]
    fn show(&mut self, ui: &mut Ui<'_>) {
        column().size_full().show(ui, |ui| {
            self.player.gestures(ui, true, &self.state);
        });
    }

    fn commit_declaration(&mut self) -> bool {
        match self.player.pending.take() {
            Some(Action::Tool(VideoTool::VideoSettings(geometry))) => {
                self.state.geometry = geometry
            }
            Some(Action::Navigate(delta)) => {
                self.state.geometry.zoom = self.state.geometry.zoom.navigate(delta)
            }
            Some(Action::Seek { position, .. }) => self.seeks.push(position),
            Some(Action::Toggle) => self.toggles += 1,
            Some(Action::Fullscreen) => self.fullscreen += 1,
            Some(other) => return self.player.apply(other),
            None => return false,
        }
        true
    }
}

#[test]
fn distinguishes_single_and_double_click_without_toggling_twice() {
    let mut app = TreeTester::new(Harness::default());
    app.click_point(100., 100.);
    app.advance(DOUBLE - Duration::from_millis(1));
    assert_eq!(app.view().toggles, 0);
    app.advance(Duration::from_millis(2));
    assert_eq!(app.view().toggles, 1);
    app.click_point(200., 200.);
    app.advance(Duration::from_millis(90));
    app.click_point(202., 202.);
    app.advance(DOUBLE);
    assert_eq!(app.view().toggles, 1);
    assert_eq!(app.view().fullscreen, 1);
}

#[test]
fn dragging_does_not_toggle_and_motion_controls_expire() {
    let mut app = TreeTester::new(Harness::default());
    app.view_mut().player.fullscreen = true;
    app.view_mut().state.wants_playback = true;
    for (phase, x) in [
        (PointerPhase::Down, 100.),
        (PointerPhase::Move, 120.),
        (PointerPhase::Up, 100.),
    ] {
        let ev = PointerEvent {
            phase,
            position: Point { x, y: 120. },
            button: Some(PointerButton::Primary),
            buttons: if phase == PointerPhase::Up { 0 } else { 1 },
            modifiers: Modifiers::empty(),
            properties: PointerProperties::default(),
        };
        app.source.dispatch(&mut app.text, UiEvent::Pointer(ev));
        app.frame();
    }
    assert!(app.view().player.controls_visible);
    app.advance(SHOW_CONTROLS + Duration::from_millis(1));
    assert!(!app.view().player.controls_visible);
    assert_eq!(app.view().toggles, 0);
}

#[test]
fn precise_wheel_accumulates_and_volume_stays_in_range() {
    let mut app = TreeTester::new(Harness::default());
    for (delta, level) in [(15., 100), (25., 95), (80., 85), (-160., 100), (1000., 0)] {
        let ev = WheelEvent {
            position: Point { x: 50., y: 120. },
            delta_x: 0.,
            delta_y: delta,
            delta_mode: WheelDeltaMode::Pixel,
            phase: GesturePhase::Changed,
            modifiers: Modifiers::empty(),
        };
        app.source.dispatch(&mut app.text, UiEvent::Wheel(ev));
        app.frame();
        assert_eq!(app.view().player.settings.volume.level(), level);
    }
}

#[test]
fn zoom_anchors_to_fitted_picture_and_dragging_never_toggles_playback() {
    let mut harness = Harness::default();
    harness.state.frame = Some(Picture::Bitmap(
        plico::Bitmap::from_rgba(2, 1, vec![255; 8]).unwrap(),
    ));
    let mut app = TreeTester::with_viewport(harness, Size::new(800., 600.));
    app.frame();
    // Picture is 800×400 with 100 px bars at the top and bottom.
    let event = WheelEvent {
        position: Point { x: 600., y: 200. },
        delta_x: 0.,
        delta_y: -10. * WHEEL_LINE_DELTA,
        delta_mode: WheelDeltaMode::Pixel,
        phase: GesturePhase::Changed,
        modifiers: if cfg!(target_os = "macos") {
            Modifiers::META
        } else {
            Modifiers::CONTROL
        },
    };
    app.source.dispatch(&mut app.text, UiEvent::Wheel(event));
    app.frame();
    assert_eq!(app.view().state.geometry.zoom.percent(), 200);
    assert_eq!(app.view().state.geometry.zoom.center(), [0.125, -0.125]);
    assert_eq!(app.view().player.settings.volume.level(), 100);
    app.source.request_rebuild();
    app.frame();
    for (phase, x, y) in [
        (PointerPhase::Down, 200., 300.),
        (PointerPhase::Move, 280., 260.),
        (PointerPhase::Move, 400., 200.),
        (PointerPhase::Up, 400., 200.),
    ] {
        let ev = PointerEvent {
            phase,
            position: Point { x, y },
            button: Some(PointerButton::Primary),
            buttons: if phase == PointerPhase::Up { 0 } else { 1 },
            modifiers: Modifiers::empty(),
            properties: PointerProperties::default(),
        };
        app.source.dispatch(&mut app.text, UiEvent::Pointer(ev));
        app.frame();
    }
    app.advance(DOUBLE + Duration::from_millis(1));
    assert_eq!(app.view().state.geometry.zoom.center(), [0., 0.]);
    assert_eq!(app.view().toggles, 0);
    assert_eq!(app.view().fullscreen, 0);
}

#[test]
fn swipe_previews_then_seeks_once_without_changing_volume() {
    let mut harness = Harness::default();
    harness.player.settings.seek_seconds = 10;
    harness.state.seekable = true;
    harness.state.duration = Some(Duration::from_secs(40));
    harness.state.position = Duration::from_secs(20);
    harness.state.state = State::Paused;
    let mut app = TreeTester::new(harness);
    app.frame();
    let wheel = |app: &mut TreeTester<Harness>, x, y, phase| {
        let ev = WheelEvent {
            position: Point { x: 50., y: 120. },
            delta_x: x,
            delta_y: y,
            delta_mode: WheelDeltaMode::Pixel,
            phase,
            modifiers: Modifiers::empty(),
        };
        app.source.dispatch(&mut app.text, UiEvent::Wheel(ev));
        app.frame();
    };
    use GesturePhase::*;
    wheel(&mut app, 10., 1., Started);
    app.advance(Duration::from_millis(80));
    wheel(&mut app, 10., 50., Changed);
    app.advance(Duration::from_millis(80));
    assert!(app.view().seeks.is_empty());
    assert_eq!(app.view().player.settings.volume.level(), 100);
    assert!(app.has_text("0:25 / 0:40"));
    app.advance(Duration::from_millis(50));
    assert_eq!(app.view().seeks, [Duration::from_secs(25)]);
    wheel(&mut app, 200., 0., Started);
    wheel(&mut app, 0., 0., Cancelled);
    app.advance(Duration::from_millis(200));
    assert_eq!(app.view().seeks.len(), 1);
    wheel(&mut app, -200., 0., Started);
    wheel(&mut app, 0., 0., Ended);
    assert_eq!(app.view().seeks[1], Duration::ZERO);
    wheel(&mut app, 200., 0., Started);
    wheel(&mut app, 0., 0., Ended);
    assert_eq!(app.view().seeks[2], Duration::from_secs(40));
    app.view_mut().state.seekable = false;
    app.source.request_rebuild();
    app.frame();
    wheel(&mut app, 40., 1., Changed);
    app.advance(Duration::from_millis(200));
    assert_eq!(app.view().seeks.len(), 3);
}

#[test]
fn shift_drag_clips_to_the_picture_and_commits_only_on_release() {
    let mut harness = Harness::default();
    harness.state.frame = Some(Picture::Bitmap(
        plico::Bitmap::from_rgba(2, 1, vec![255; 8]).unwrap(),
    ));
    let mut app = TreeTester::with_viewport(harness, Size::new(800., 600.));
    app.frame();
    let send = |app: &mut TreeTester<Harness>, phase, x, y| {
        let event = PointerEvent {
            phase,
            position: Point { x, y },
            button: (phase != PointerPhase::Move).then_some(PointerButton::Primary),
            buttons: u32::from(phase != PointerPhase::Up),
            modifiers: if phase == PointerPhase::Down {
                Modifiers::SHIFT
            } else {
                Modifiers::empty()
            },
            properties: PointerProperties::default(),
        };
        app.source.dispatch(&mut app.text, UiEvent::Pointer(event));
        app.frame();
    };
    for phase in [PointerPhase::Cancel, PointerPhase::Up] {
        send(&mut app, PointerPhase::Down, 600., 400.);
        send(&mut app, PointerPhase::Move, 200., 40.);
        assert!(app.view().state.geometry.selection == Default::default());
        send(&mut app, phase, 200., 40.);
    }
    app.advance(DOUBLE);
    assert_eq!(
        app.view().state.geometry.selection.bounds(),
        [[0.25, 0.], [0.75, 0.75]]
    );
    assert_eq!(app.view().toggles, 0);
    assert_eq!(app.view().fullscreen, 0);
}
