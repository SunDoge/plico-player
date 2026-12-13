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
        self.player.playback_feedback(ui.now(), &self.state);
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
            None => return self.player.commit_declaration(),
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

#[test]
fn paused_track_feedback_expires_without_a_new_video_frame() {
    let mut harness = Harness::default();
    harness.state.state = State::Paused;
    harness.player.feedback = Some(crate::playback::Feedback::Track(
        crate::playback::TrackCycle::Subtitle(Lane::Secondary),
    ));
    let mut app = TreeTester::new(harness);
    let label = "Secondary subtitles · Off";
    assert!(app.has_text(label));
    app.advance(SHOW_NOTICE - Duration::from_millis(1));
    assert!(app.has_text(label));
    app.advance(Duration::from_millis(1));
    assert!(!app.has_text(label));
}

fn held_video() -> Harness {
    let mut harness = Harness::default();
    harness.state.frame = Some(Picture::Bitmap(
        plico::Bitmap::from_rgba(2, 1, vec![255; 8]).unwrap(),
    ));
    harness.state.wants_playback = true;
    harness.player.settings.speed = Speed::FASTER;
    harness
}

fn pointer(app: &mut TreeTester<impl TreeView>, phase: PointerPhase) {
    let ev = PointerEvent {
        phase,
        position: Point { x: 200., y: 200. },
        button: Some(PointerButton::Primary),
        buttons: u32::from(phase == PointerPhase::Down),
        modifiers: Modifiers::empty(),
        properties: PointerProperties::default(),
    };
    app.source.dispatch(&mut app.text, UiEvent::Pointer(ev));
    app.frame();
}

#[test]
fn hold_releases_on_pointer_up_cancel_and_window_blur() {
    for end in [Some(PointerPhase::Up), Some(PointerPhase::Cancel), None] {
        let mut app = TreeTester::new(held_video());
        app.source.dispatch(&mut app.text, UiEvent::Focus(true));
        pointer(&mut app, PointerPhase::Down);
        app.advance(FAST_FORWARD - Duration::from_millis(1));
        assert_eq!(app.view().player.fast_forward, None);
        app.advance(Duration::from_millis(2));
        assert_eq!(app.view().player.fast_forward, Some(Speed::DOUBLE));
        assert_eq!(app.view().player.settings.speed, Speed::FASTER);
        if let Some(phase) = end {
            pointer(&mut app, phase);
        } else {
            app.source.dispatch(&mut app.text, UiEvent::Focus(false));
            app.frame();
        }
        assert_eq!(app.view().player.fast_forward, None);
        app.advance(DOUBLE);
        assert_eq!(app.view().toggles, 0);
    }
}

#[test]
#[ignore = "tools/test-video.sh generates a long seekable video"]
fn video_hold_restores_playback_rate() {
    check_hold("PLICO_TEST_RESTART", false);
}

#[test]
#[ignore = "tools/test-music.sh supplies a private audio sink"]
fn video_hold_with_audio() {
    check_hold("PLICO_TEST_AUDIO", true);
}

fn check_hold(var: &str, audio: bool) {
    let mut player = PlayerView::default();
    player.settings.speed = Speed::FASTER;
    let file = PathBuf::from(std::env::var_os(var).unwrap());
    player.open(file, Some((Duration::ZERO, true)));
    crate::view::tests::wait(&mut player, &mut |s| {
        s.frame.is_some() && s.state == State::Playing
    });
    let mut app = TreeTester::with_viewport(player, Size::new(960., 640.));
    for target in [Speed::DOUBLE, Speed::TRIPLE] {
        app.view_mut().settings.hold_speed = Some(target);
        pointer(&mut app, PointerPhase::Down);
        app.advance(FAST_FORWARD);
        for speed in [target, Speed::FASTER] {
            if speed == Speed::FASTER {
                pointer(&mut app, PointerPhase::Up);
            }
            let mut first = None;
            crate::view::tests::wait(app.view_mut(), &mut |s| {
                assert!(s.error.is_none(), "{:?}", s.error);
                if s.speed != speed || s.state != State::Playing {
                    return false;
                }
                assert_eq!(s.audio.is_some(), audio);
                let start = first.get_or_insert(s.position);
                s.position >= *start + Duration::from_millis(400)
            });
        }
        assert_eq!(app.view().settings.speed, Speed::FASTER);
    }
}

#[test]
fn hold_respects_preference_and_never_slows_playback() {
    for rate in [
        None,
        Some(Speed::FASTER),
        Some(Speed::TRIPLE),
        Some(Speed::MAX),
    ] {
        let mut harness = held_video();
        harness.player.settings.hold_speed = rate;
        if rate == Some(Speed::FASTER) {
            harness.player.settings.speed = Speed::DOUBLE;
        }
        let saved = harness.player.settings.speed;
        let mut app = TreeTester::new(harness);
        pointer(&mut app, PointerPhase::Down);
        app.advance(FAST_FORWARD);
        let expected = rate.filter(|r| r.factor() > saved.factor());
        assert_eq!(app.view().player.fast_forward, expected);
        if let Some(speed) = expected {
            assert!(app.has_text(&format!("Fast forward · {}", speed.label())));
        }
        pointer(&mut app, PointerPhase::Up);
        assert_eq!(app.view().player.fast_forward, None);
        assert_eq!(app.view().player.settings.speed, saved);
    }
}

#[test]
fn dragging_after_hold_immediately_restores_speed() {
    let mut app = TreeTester::new(held_video());
    pointer(&mut app, PointerPhase::Down);
    app.advance(FAST_FORWARD);
    assert_eq!(app.view().player.fast_forward, Some(Speed::DOUBLE));
    app.source.dispatch(
        &mut app.text,
        UiEvent::Pointer(PointerEvent {
            phase: PointerPhase::Move,
            position: Point { x: 310., y: 200. },
            button: None,
            buttons: 1,
            modifiers: Modifiers::empty(),
            properties: PointerProperties::default(),
        }),
    );
    app.frame();
    assert_eq!(app.view().player.fast_forward, None);
    pointer(&mut app, PointerPhase::Up);
    app.advance(DOUBLE);
    assert_eq!(app.view().toggles, 0);
}

#[test]
fn native_pinch_tracks_fitted_picture_and_accumulates_fractional_updates() {
    use GesturePhase::*;
    let mut harness = Harness::default();
    harness.state.frame = Some(Picture::Bitmap(
        plico::Bitmap::from_rgba(2, 1, vec![255; 8]).unwrap(),
    ));
    let mut app = TreeTester::with_viewport(harness, Size::new(800., 600.));
    app.frame();
    app.source.dispatch(
        &mut app.text,
        UiEvent::Pointer(PointerEvent {
            phase: PointerPhase::Move,
            position: Point { x: 600., y: 200. },
            button: None,
            buttons: 0,
            modifiers: Modifiers::empty(),
            properties: PointerProperties::default(),
        }),
    );
    app.frame();
    let pinch = |app: &mut TreeTester<Harness>, position, delta, phase| {
        app.source.dispatch(
            &mut app.text,
            UiEvent::Gesture(plico_renderer::GestureEvent::Pinch {
                position,
                delta,
                phase,
            }),
        );
    };
    pinch(&mut app, None, 1., Started);
    app.frame();
    assert_eq!(app.view().state.geometry.zoom.percent(), 200);
    assert_eq!(app.view().state.geometry.zoom.center(), [0.125, -0.125]);
    for _ in 0..4 {
        pinch(&mut app, Some(Point { x: 400., y: 300. }), 0.001, Changed);
    }
    app.frame();
    assert_eq!(app.view().state.geometry.zoom.percent(), 201);
    assert_eq!(app.view().state.geometry.zoom.center(), [0.125, -0.125]);
    pinch(&mut app, None, -1., Cancelled);
    app.frame();
    assert_eq!(app.view().state.geometry.zoom.percent(), 201);
    pinch(&mut app, None, 4., Started);
    app.frame();
    assert_eq!(app.view().state.geometry.zoom.percent(), 400);
    pinch(&mut app, None, -1., Ended);
    app.frame();
    assert_eq!(
        app.view().state.geometry.zoom,
        crate::playback::Zoom::default()
    );
    assert_eq!(app.view().toggles, 0);
}

#[test]
fn scroll_mappings_can_swap_disable_and_cancel_pending_seek() {
    let mut harness = Harness::default();
    harness.player.settings.horizontal_wheel = WheelAction::Volume;
    harness.player.settings.vertical_wheel = WheelAction::Seek;
    harness.state.seekable = true;
    harness.state.duration = Some(Duration::from_secs(60));
    harness.state.position = Duration::from_secs(10);
    harness.state.frame = Some(Picture::Bitmap(
        plico::Bitmap::from_rgba(2, 1, vec![255; 8]).unwrap(),
    ));
    let mut app = TreeTester::new(harness);
    app.frame();
    let wheel = |app: &mut TreeTester<Harness>, x, y, modifiers| {
        app.source.dispatch(
            &mut app.text,
            UiEvent::Wheel(WheelEvent {
                position: Point { x: 100., y: 100. },
                delta_x: x,
                delta_y: y,
                delta_mode: WheelDeltaMode::Pixel,
                phase: GesturePhase::Started,
                modifiers,
            }),
        );
        app.frame();
    };
    wheel(&mut app, -40., 0., Modifiers::empty());
    assert_eq!(app.view().player.settings.volume.level(), 95);
    wheel(&mut app, 0., -40., Modifiers::empty());
    app.advance(Duration::from_millis(150));
    assert_eq!(app.view().seeks, [Duration::from_secs(15)]);
    wheel(&mut app, 0., 40., Modifiers::empty());
    app.view_mut().player.settings.vertical_wheel = WheelAction::Off;
    app.view_mut().player.settings.horizontal_wheel = WheelAction::Zoom;
    app.source.request_rebuild();
    app.frame();
    wheel(&mut app, 0., 40., Modifiers::empty());
    app.advance(Duration::from_millis(150));
    assert_eq!(app.view().seeks.len(), 1);
    assert_eq!(app.view().player.settings.volume.level(), 95);
    wheel(&mut app, 40., 0., Modifiers::empty());
    assert_eq!(app.view().state.geometry.zoom.percent(), 110);
    wheel(&mut app, 0., 40., Modifiers::SHIFT);
    app.advance(Duration::from_millis(150));
    assert_eq!(
        app.view().seeks,
        [Duration::from_secs(15), Duration::from_secs(5)]
    );
}

#[test]
fn disabled_double_click_makes_transport_immediate_without_breaking_hold() {
    let mut harness = held_video();
    harness.player.settings.double_click = ClickAction::Off;
    let mut app = TreeTester::new(harness);
    app.click_point(200., 200.);
    assert_eq!(app.view().toggles, 1);
    app.click_point(200., 200.);
    assert_eq!(app.view().toggles, 2);
    pointer(&mut app, PointerPhase::Down);
    app.advance(FAST_FORWARD);
    assert_eq!(app.view().player.fast_forward, Some(Speed::DOUBLE));
    pointer(&mut app, PointerPhase::Up);
    app.advance(DOUBLE);
    assert_eq!(app.view().toggles, 2);
    assert_eq!(app.view().fullscreen, 0);
}

#[test]
fn double_click_seeks_by_side_clamps_and_respects_live_streams() {
    let mut harness = held_video();
    harness.player.settings.single_click = ClickAction::Off;
    harness.player.settings.double_click = ClickAction::SeekSides;
    harness.player.settings.seek_seconds = 10;
    harness.state.position = Duration::from_secs(7);
    harness.state.duration = Some(Duration::from_secs(15));
    harness.state.seekable = true;
    let mut app = TreeTester::with_viewport(harness, Size::new(900., 600.));
    app.click_point(50., 200.);
    app.advance(DOUBLE);
    assert!(app.view().seeks.is_empty());
    for x in [50., 850., 450.] {
        app.click_point(x, 200.);
        app.click_point(x, 200.);
    }
    assert_eq!(app.view().seeks, [Duration::ZERO, Duration::from_secs(15)]);
    assert_eq!(app.view().toggles, 1);
    app.view_mut().state.seekable = false;
    app.source.request_rebuild();
    app.frame();
    app.click_point(50., 200.);
    app.click_point(50., 200.);
    assert_eq!(app.view().seeks.len(), 2);
    assert_eq!(app.view().toggles, 1);
    assert_eq!(app.view().fullscreen, 0);
}

#[test]
fn changing_mapping_or_cancelling_second_press_discards_pending_click() {
    let mut app = TreeTester::new(held_video());
    app.click_point(200., 200.);
    pointer(&mut app, PointerPhase::Down);
    pointer(&mut app, PointerPhase::Cancel);
    app.advance(DOUBLE);
    assert_eq!(app.view().toggles, 0);
    app.click_point(200., 200.);
    app.view_mut().player.settings.single_click = ClickAction::Fullscreen;
    app.source.request_rebuild();
    app.frame();
    app.advance(DOUBLE);
    assert_eq!(app.view().toggles, 0);
    assert_eq!(app.view().fullscreen, 0);
    app.click_point(200., 200.);
    app.advance(DOUBLE);
    assert_eq!(app.view().fullscreen, 1);
}

#[test]
#[ignore = "tools/test-video.sh supplies the 12-second fixture"]
fn video_side_clicks_seek_while_paused_and_center_resumes() {
    let mut player = PlayerView::default();
    player.settings.double_click = ClickAction::SeekSides;
    player.settings.seek_seconds = 5;
    let file = PathBuf::from(std::env::var_os("PLICO_TEST_RESTART").unwrap());
    player.open(file, Some((Duration::ZERO, false)));
    crate::view::tests::wait(&mut player, &mut |s| {
        s.frame.is_some() && s.state == State::Paused
    });
    let mut app = TreeTester::with_viewport(player, Size::new(960., 640.));
    app.frame();
    for (x, seconds) in [(800., 5), (160., 0)] {
        app.click_point(x, 230.);
        app.click_point(x, 230.);
        crate::view::tests::wait(app.view_mut(), &mut |s| {
            assert!(!s.wants_playback);
            s.state == State::Paused && s.position == Duration::from_secs(seconds)
        });
        app.source.request_rebuild();
        app.frame();
    }
    app.click_point(480., 230.);
    app.click_point(480., 230.);
    crate::view::tests::wait(app.view_mut(), &mut |s| s.state == State::Playing);
}
