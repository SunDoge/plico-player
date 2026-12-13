use super::*;
use plico_renderer::{Point, PointerEvent, PointerPhase, PointerProperties, UiEvent};
use plico_tree::Size;

struct Video(Harness);

impl TreeView for Video {
    #[component]
    fn show(&mut self, ui: &mut Ui<'_>) {
        column().size_full().show(ui, |ui| {
            self.0.player.immersive(ui, &self.0.state, "Movie");
        });
    }
    fn commit_declaration(&mut self) -> bool {
        self.0.commit_declaration()
    }
}

fn player(width: u32, height: u32, fullscreen: bool) -> TreeTester<Video> {
    let mut view = Harness::new();
    view.state.state = State::Playing;
    view.state.frame = Some(Picture::Bitmap(
        plico::Bitmap::from_rgba(2, 1, vec![255; 8]).unwrap(),
    ));
    view.state.wants_playback = true;
    view.state.primary.caption = Some("Subtitle".into());
    view.state.secondary.caption = Some("Translation".into());
    view.player.fullscreen = fullscreen;
    assert!(view.player.floating_controls(&view.state));
    view.player.settings.auto_hide_controls = false;
    assert_eq!(view.player.floating_controls(&view.state), fullscreen);
    view.player.settings.auto_hide_controls = true;
    view.player.panel = Some(Panel::Playlist);
    assert!(!view.player.floating_controls(&view.state));
    view.player.panel = None;
    TreeTester::with_viewport(Video(view), Size::new(width as f32, height as f32))
}

fn move_to(app: &mut TreeTester<Video>, x: f64, y: f64) {
    let event = PointerEvent {
        phase: PointerPhase::Move,
        position: Point { x, y },
        button: None,
        buttons: 0,
        modifiers: Modifiers::empty(),
        properties: PointerProperties::default(),
    };
    app.source.dispatch(&mut app.text, UiEvent::Pointer(event));
    app.frame();
}

#[test]
fn video_and_subtitles_stay_fixed_while_controls_fade_and_return() {
    for (width, height, full) in [(390, 300, false), (960, 620, false), (1920, 1080, true)] {
        let mut app = player(width, height, full);
        let area = app.find("Video").unwrap().bounds;
        assert_eq!(area, [0., 0., width as f32, height as f32]);
        let caption = app.text_bounds("Subtitle").unwrap();
        let translation = app.text_bounds("Translation").unwrap();
        assert!(translation.y1 < caption.y0);
        let pause = app.find("Pause").unwrap().bounds;
        assert!(caption.y1 < f64::from(pause[1]));
        assert!((pause[0] + pause[2] - width as f32).abs() < 2.);
        app.advance(Duration::from_millis(1900));
        assert!(app.find("Pause").is_some());
        app.advance(Duration::from_millis(400));
        app.advance(Duration::from_millis(200));
        assert!(app.find("Pause").is_none());
        assert!(app.find("Playback position").is_none());
        assert_eq!(app.find("Video").unwrap().bounds, area);
        assert_eq!(app.text_bounds("Subtitle").unwrap(), caption);
        assert_eq!(app.text_bounds("Translation").unwrap(), translation);
        move_to(&mut app, 150., 150.);
        app.advance(Duration::from_millis(200));
        assert_eq!(app.find("Pause").unwrap().bounds, pause);
        assert_eq!(app.find("Video").unwrap().bounds, area);
        assert_eq!(app.text_bounds("Subtitle").unwrap(), caption);
        assert_eq!(app.text_bounds("Translation").unwrap(), translation);
        app.click("Pause");
        assert!(matches!(app.view().0.action, Some(Action::Toggle)));
    }
}

#[test]
fn idle_transport_stays_available_over_the_bar_and_when_paused() {
    let mut app = player(960, 620, false);
    move_to(&mut app, 480., 584.);
    app.advance(Duration::from_secs(3));
    app.advance(Duration::from_millis(200));
    assert!(app.find("Pause").is_some());
    app.view_mut().0.state.wants_playback = false;
    app.view_mut().0.state.state = State::Paused;
    move_to(&mut app, 480., 300.);
    app.advance(Duration::from_secs(4));
    assert!(app.find("Play").is_some());
}

#[test]
fn speed_popup_does_not_expire_while_choosing_a_rate() {
    let mut app = player(960, 620, false);
    app.click("Playback speed");
    app.advance(Duration::from_millis(300));
    let rect = app.text_bounds("1.5×").unwrap();
    let (x, y, right, bottom) = (rect.x0, rect.y0, rect.x1, rect.y1);
    move_to(&mut app, (x + right) / 2., (y + bottom) / 2.);
    app.advance(Duration::from_secs(3));
    app.advance(Duration::from_millis(200));
    assert!(app.has_text("1.5×"));
    app.click_point(((x + right) / 2.) as f32, ((y + bottom) / 2.) as f32);
    assert!(matches!(
        app.view().0.action,
        Some(Action::Speed(Speed::FASTER))
    ));
}

#[test]
fn tab_reveals_the_transport_after_idle() {
    let mut app = player(960, 620, false);
    app.advance(Duration::from_secs(3));
    app.advance(Duration::from_millis(200));
    assert!(app.find("Pause").is_none());
    app.press_key("Tab");
    app.advance(Duration::from_millis(200));
    assert!(app.find("Pause").is_some());
    app.press_key("Tab");
    app.advance(Duration::from_secs(3));
    assert!(app.find("Pause").is_some());
}

#[test]
fn stationary_pointer_on_video_does_not_pin_after_resume() {
    let mut app = player(960, 620, false);
    move_to(&mut app, 400., 200.);
    app.view_mut().0.player.apply(Action::Toggle);
    app.view_mut().0.state.wants_playback = false;
    app.resize(961, 620);
    app.frame();
    app.view_mut().0.player.apply(Action::Toggle);
    app.view_mut().0.state.wants_playback = true;
    app.resize(960, 620);
    app.frame();
    app.advance(Duration::from_secs(3));
    app.advance(Duration::from_millis(200));
    assert!(app.find("Pause").is_none());
}

#[test]
fn idle_video_hides_cursor_until_motion_or_pause() {
    use plico::CursorStyle;
    use plico_renderer::FrameSource;
    for full in [true, false] {
        let mut app = player(960, 620, full);
        move_to(&mut app, 400., 250.);
        assert_eq!(app.source.pointer_cursor(), CursorStyle::Default);
        app.advance(Duration::from_millis(2100));
        assert_eq!(app.source.pointer_cursor(), CursorStyle::Hidden);
        move_to(&mut app, 401., 250.);
        assert_eq!(app.source.pointer_cursor(), CursorStyle::Default);
        app.advance(Duration::from_secs(3));
        assert_eq!(app.source.pointer_cursor(), CursorStyle::Hidden);
        app.view_mut().0.state.wants_playback = false;
        app.resize(961, 620);
        app.frame();
        app.advance(Duration::from_secs(3));
        assert_eq!(app.source.pointer_cursor(), CursorStyle::Default);
        app.view_mut().0.state.wants_playback = true;
        app.resize(960, 620);
        app.frame();
        assert_eq!(app.source.pointer_cursor(), CursorStyle::Default);
        app.advance(Duration::from_secs(3));
        assert_eq!(app.source.pointer_cursor(), CursorStyle::Hidden);
        app.press_key("Tab");
        assert_ne!(app.source.pointer_cursor(), CursorStyle::Hidden);
    }
}

#[test]
fn glass_only_samples_video_while_visible_and_transparency_allowed() {
    use plico_renderer::{FrameSource, PaintCommand, WindowMetrics};
    let mut app = player(960, 620, false);
    let count = |app: &TreeTester<Video>| {
        app.scene
            .flattened()
            .commands
            .iter()
            .filter(|c| matches!(c, PaintCommand::Shader { effect, .. } if effect.reads_backdrop()))
            .count()
    };
    let pause = app.find("Pause").unwrap().bounds;
    assert_eq!(count(&app), 2);
    for reduced_transparency in [true, false] {
        app.source
            .handle_event(UiEvent::WindowMetrics(WindowMetrics {
                reduced_transparency,
                ..WindowMetrics::default()
            }));
        app.frame();
        assert_eq!(count(&app), if reduced_transparency { 0 } else { 2 });
        assert_eq!(app.find("Pause").unwrap().bounds, pause);
    }
    for glass in [false, true] {
        app.view_mut().0.player.settings.glass_controls = glass;
        app.source.request_rebuild();
        app.frame();
        assert_eq!(count(&app), if glass { 2 } else { 0 });
        assert_eq!(app.find("Pause").unwrap().bounds, pause);
    }
    app.advance(Duration::from_secs(3));
    app.advance(Duration::from_millis(200));
    assert_eq!(count(&app), 0);
}
