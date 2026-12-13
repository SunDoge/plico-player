use super::*;
use plico_tree::TreeTester;

struct Harness {
    player: PlayerView,
    state: Snapshot,
    action: Option<Action>,
}

impl Harness {
    fn new() -> Self {
        Self {
            player: PlayerView::with_files(vec!["a.mp4".into(), "b.mp4".into()]),
            state: Snapshot {
                state: State::Paused,
                duration: Some(Duration::from_secs(5400)),
                position: Duration::from_secs(4020),
                seekable: true,
                ..Default::default()
            },
            action: None,
        }
    }
}

impl TreeView for Harness {
    #[component]
    fn show(&mut self, ui: &mut Ui<'_>) {
        column().width_full().padding(16.).show(ui, |ui| {
            self.player
                .header(ui, &self.state, "A very long title ".repeat(10).as_str());
            self.player.controls(ui, &self.state);
        });
    }

    fn commit_declaration(&mut self) -> bool {
        if let Some(action) = self.player.pending.take() {
            if let Action::Settings(_) = action {
                return self.player.apply(action);
            }
            self.action = Some(action);
        }
        false
    }
}

#[test]
fn centered_transport_survives_overflow_and_playlist_breakpoints() {
    let mut app = TreeTester::new(Harness::new());
    for width in [960, 660, 640, 390, 470, 680, 840] {
        app.resize(width, 330);
        app.frame();
        let [left, _, right, _] = app.find("Play").unwrap().bounds;
        assert!((left + right - width as f32).abs() < 2., "width {width}");
        assert_eq!(app.find("Next").is_some(), width >= 660);
        assert_eq!(app.find("Previous").is_some(), width >= 660);
        let stamp = app.find("Jump to time, 1:07:00 / 1:30:00").unwrap();
        let back = app
            .find("Previous")
            .or_else(|| app.find("Seek backward"))
            .unwrap();
        assert!(stamp.bounds[2] <= back.bounds[0]);
        let clock = app.find("Show remaining media time, 1:30:00");
        assert_eq!(clock.is_some(), width >= 470);
        if let Some(clock) = clock {
            assert!(stamp.bounds[2] <= clock.bounds[0]);
            assert!(clock.bounds[2] <= back.bounds[0], "width {width}");
        }
    }
}

#[test]
fn overflow_menu_dispatches_hidden_action() {
    let mut app = TreeTester::new(Harness::new());
    app.resize(390, 330);
    app.frame();
    assert!(app.find("Settings").is_none());
    app.click("More");
    app.press_key("End");
    app.press_key("Enter");
    assert!(matches!(
        app.view().action,
        Some(Action::Panel(Panel::Settings))
    ));
}

#[test]
fn seek_buttons_respect_preferences_preview_and_bounds() {
    let mut harness = Harness::new();
    harness.player.settings.seek_seconds = 10;
    harness.state.position = Duration::from_secs(6);
    let mut app = TreeTester::new(harness);
    app.click("Seek backward");
    assert!(matches!(app.view().action, Some(Action::Seek { position, .. }) if position.is_zero()));
    app.click("Seek forward");
    assert!(
        matches!(app.view().action, Some(Action::Seek { position, .. }) if position.as_secs() == 16)
    );
    let mut harness = Harness::new();
    harness.player.seek_preview = Some((Duration::from_secs(5399), Duration::ZERO));
    assert!(
        matches!(harness.player.relative_seek(&harness.state,true, Duration::ZERO), Some(Action::Seek{position,..}) if position.as_secs() == 5400)
    );
    harness.state.seekable = false;
    assert!(
        harness
            .player
            .relative_seek(&harness.state, false, Duration::ZERO)
            .is_none()
    );
}

mod floating;

#[test]
fn clock_cycles_independently_of_jump_and_tracks_seek_preview() {
    let mut harness = Harness::new();
    harness.state.speed = Speed::DOUBLE;
    harness.player.seek_preview = Some((Duration::from_millis(4020500), Duration::ZERO));
    let mut app = TreeTester::new(harness);
    app.resize(840, 330);
    app.frame();
    for (label, expected) in [
        ("Show remaining media time, 1:30:00", ClockMode::Remaining),
        ("Show watch time at 2×, −23:00", ClockMode::Watch),
        ("Show total duration, ≈11:30", ClockMode::Total),
    ] {
        app.click(label);
        assert!(app.view().action.is_none());
        assert!(app.view().player.settings.clock_mode == expected);
    }
    app.click("Jump to time, 1:07:00 / 1:30:00");
    assert!(matches!(app.view().action, Some(Action::Jump)));
}

#[test]
fn countdown_uses_scrub_position_and_ignores_unknown_duration() {
    let clock = |scrubbing, duration, label: &str| {
        let mut harness = Harness::new();
        harness.player.settings.clock_mode = ClockMode::Watch;
        harness.state.speed = Speed::HALF;
        harness.player.scrubbing = Some(scrubbing);
        harness.state.duration = duration;
        let mut app = TreeTester::new(harness);
        app.resize(640, 330);
        app.frame();
        app.find(label).unwrap()
    };
    let duration = Some(Duration::from_secs(5400));
    assert!(!clock(5399.9, duration, "Show total duration, ≈0:01").disabled);
    assert!(!clock(5401., duration, "Show total duration, ≈0:00").disabled);
    assert!(clock(0., None, "Show total duration, –:––").disabled);
}

#[test]
fn volume_limit_survives_mute_and_old_preferences_do_not_enable_boost() {
    let old: Volume = serde_json::from_str(r#"{"muted":false,"level":170}"#).unwrap();
    let mut volume = old.validated();
    assert_eq!(volume.level(), 100);
    assert_eq!(volume.step(true), 100);
    volume.set_limit(200);
    assert_eq!(volume.level(), 100);
    volume.set(volume.adjusted(130));
    assert_eq!(volume.gain(), 2.);
    volume.toggle();
    assert_eq!(volume.gain(), 0.);
    volume.set(volume.step(false));
    assert_eq!(volume.gain(), 0.);
    assert_eq!(volume.step(true), 5);
    volume.set_limit(150);
    assert_eq!(volume.gain(), 0.);
    let mut restored: Volume =
        serde_json::from_str(&serde_json::to_string(&volume).unwrap()).unwrap();
    restored = restored.validated();
    restored.toggle();
    assert_eq!(restored.gain(), 1.5);
    restored.set_limit(255);
    assert_eq!(restored.level(), 100);
    assert_eq!(restored.limit(), 100);
}

#[test]
fn boosted_slider_uses_the_same_limit_as_keyboard_and_wheel() {
    let mut h = Harness::new();
    h.player.settings.volume.set_limit(200);
    let mut app = TreeTester::with_viewport(h, plico_tree::Size::new(960., 330.));
    app.frame();
    let [_, top, right, bottom] = app.find("Volume").unwrap().bounds;
    app.click_point(right - 1., (top + bottom) / 2.);
    assert!(matches!(app.view().action, Some(Action::Volume(200))));
}
