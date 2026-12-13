use super::*;
use plico_renderer::{Point, PointerEvent, PointerPhase, PointerProperties, UiEvent};
use plico_tree::TreeTester;

#[derive(Default)]
struct Harness {
    player: PlayerView,
    seeks: Vec<Duration>,
    length: Option<Duration>,
}

impl TreeView for Harness {
    #[component]
    fn show(&mut self, ui: &mut Ui<'_>) {
        column().width_full().padding_top(180.).show(ui, |ui| {
            self.player.timeline(
                ui,
                &Snapshot {
                    duration: self.length.or(Some(Duration::from_secs(60))),
                    seekable: true,
                    state: State::Paused,
                    ..Default::default()
                },
            );
        });
    }
    fn commit_declaration(&mut self) -> bool {
        if let Some(Action::Seek { position, .. }) = self.player.pending.take() {
            self.seeks.push(position);
        }
        false
    }
}

#[test]
fn hovering_a_paused_timeline_never_seeks_and_drag_commits_once() {
    let mut app = TreeTester::new(Harness::default());
    let pointer = |app: &mut TreeTester<Harness>, phase, x, pressed| {
        let event = PointerEvent {
            phase,
            position: Point { x, y: 198. },
            button: Some(plico_renderer::PointerButton::Primary),
            buttons: u32::from(pressed),
            modifiers: Modifiers::empty(),
            properties: PointerProperties::default(),
        };
        app.source.dispatch(&mut app.text, UiEvent::Pointer(event));
        app.frame();
    };
    assert!(app.find("Playback position").is_some());
    for (x, time) in [(2., "0:00"), (400., "0:30"), (798., "1:00")] {
        pointer(&mut app, PointerPhase::Move, x, false);
        let bounds = app.text_bounds(time).unwrap();
        assert!(bounds.x0 >= 0. && bounds.x1 <= 800.);
    }
    pointer(&mut app, PointerPhase::Down, 200., true);
    pointer(&mut app, PointerPhase::Move, 400., true);
    assert!(app.view().seeks.is_empty());
    pointer(&mut app, PointerPhase::Up, 400., false);
    assert_eq!(app.view().seeks, [Duration::from_secs(30)]);
    pointer(&mut app, PointerPhase::Leave, 400., false);
    assert!(!app.has_text("0:30"));
}

#[test]
#[ignore = "run tools/test-tracks.sh with Vulkan rendering"]
fn thumbnail_latest_request_and_file_switch() {
    let file = PathBuf::from(std::env::var_os("PLICO_TEST_TRACKS").unwrap());
    let mut view = PlayerView::default();
    let request = |ms| Request {
        index: -1,
        at: Duration::from_millis(ms),
        geometry: Default::default(),
    };
    let wait = |view: &mut PlayerView, file: &Path, key: Request| {
        let start = std::time::Instant::now();
        loop {
            view.poll_updates();
            if let Some(bitmap) = view.thumbnails.lookup(file, key, &None) {
                assert_eq!(bitmap.dimensions(), [320, 180]);
                return bitmap.pixels()[4 * (90 * 320 + 160)..][..3].to_vec();
            }
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    let first = file.with_file_name("red-blue.mkv");
    let second = file.with_file_name("green.mkv");
    for i in 0..300 {
        view.thumbnails
            .lookup(&first, request((i % 8) * 250), &None);
    }
    let blue = wait(&mut view, &first, request(1750));
    assert!(blue[2] > 200 && blue[0] < 50);
    let red = wait(&mut view, &first, request(250));
    assert!(red[0] > 200 && red[2] < 50);
    for ms in [960, 970, 990, 1000, 1010, 980] {
        let rgb = wait(&mut view, &first, request(ms));
        assert!(rgb[if ms < 1000 { 0 } else { 2 }] > 200, "{ms} {rgb:?}");
    }
    view.thumbnails.lookup(&first, request(500), &None);
    view.stop();
    let green = wait(&mut view, &second, request(250));
    assert!(green[1] > 200 && green[0] < 50 && green[2] < 50);
}

#[test]
#[ignore = "run tools/test-angles.sh with Vulkan rendering"]
fn video_angle_thumbnails_follow_stream_at_same_time() {
    let file = PathBuf::from(std::env::var_os("PLICO_TEST_ANGLES").unwrap());
    let mut view = PlayerView::default();
    for index in [0, 1, 2, 0] {
        let request = Request {
            at: Duration::from_secs(3),
            index,
            geometry: Default::default(),
        };
        let start = std::time::Instant::now();
        loop {
            view.poll_updates();
            if let Some(bitmap) = view.thumbnails.lookup(&file, request, &None) {
                let center = bitmap.pixels().len() / 2 + bitmap.dimensions()[0] as usize * 2;
                let pixel = &bitmap.pixels()[center..center + 3];
                assert!(
                    pixel[index as usize] > 200 && pixel[(index as usize + 1) % 3] < 50,
                    "{index} {pixel:?}"
                );
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(8));
            std::thread::sleep(Duration::from_millis(4));
        }
    }
}

#[test]
fn scrubbing_bridges_only_nearby_samples_from_the_same_view() {
    let mut previews = Thumbnails::default();
    let target = Request {
        at: Duration::from_secs(4),
        index: 1,
        geometry: Default::default(),
    };
    for (delta, value) in [(250, 12), (500, 23)] {
        let key = Request {
            at: target.at + Duration::from_millis(delta),
            ..target
        };
        previews
            .cache
            .push_front((key, Bitmap::from_rgba(1, 1, vec![value; 4]).unwrap()));
    }
    let range = Duration::from_millis(500);
    assert_eq!(previews.closest(target, range).unwrap().pixels()[0], 12);
    assert!(
        previews
            .closest(target, Duration::from_millis(249))
            .is_none()
    );
    assert!(
        previews
            .closest(Request { index: 0, ..target }, range)
            .is_none()
    );
    let mut rotated = target;
    rotated.geometry.turns = 1;
    assert!(previews.closest(rotated, range).is_none());
    previews.stop();
    assert!(previews.closest(target, range).is_none());
}

#[test]
fn fine_drag_tracks_deltas_and_cancel_does_not_commit() {
    use PointerPhase::{Cancel, Down, Move, Up};
    let mut app = TreeTester::new(Harness {
        length: Some(Duration::from_secs(7200)),
        ..Default::default()
    });
    let pointer = |app: &mut TreeTester<Harness>, phase, x, fine| {
        app.source.dispatch(
            &mut app.text,
            UiEvent::Pointer(PointerEvent {
                phase,
                position: Point { x, y: 198. },
                button: Some(plico_renderer::PointerButton::Primary),
                buttons: u32::from(matches!(phase, Down | Move)),
                modifiers: if fine {
                    Modifiers::SHIFT
                } else {
                    Modifiers::empty()
                },
                properties: PointerProperties::default(),
            }),
        );
        app.frame();
    };
    pointer(&mut app, Down, 400., false);
    pointer(&mut app, Move, 412., true);
    assert!(app.has_text("Fine · 1:00:00.120"));
    pointer(&mut app, Move, 412., false);
    assert_eq!(app.view().player.scrubbing, Some(3600.12));
    pointer(&mut app, Cancel, 412., false);
    assert!(app.view().seeks.is_empty());
    assert_eq!(app.view().player.scrubbing, None);
    pointer(&mut app, Down, 400., true);
    pointer(&mut app, Move, 394., true);
    assert!(app.has_text("Fine · 59:59.940"));
    pointer(&mut app, Up, 394., false);
    assert_eq!(app.view().seeks, [Duration::from_millis(3599940)]);
}
