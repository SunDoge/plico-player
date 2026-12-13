use super::*;

#[test]
fn roundtrip_is_sorted_local_and_file_specific() {
    let root = tempfile::tempdir().unwrap();
    let dirs = plico_platform::app_dirs::AppDirectories::isolated(root.path(), root.path());
    let load = || Bookmarks::from_store(Preferences::new(&dirs));
    let movie = root.path().join("电影.mkv");
    let mut marks = load();
    marks.open(&movie);
    marks.save(Mark(3200, None), Some(" Three ".into()));
    marks.save(Mark(1100, None), Some("One".into()));
    marks.save(Mark(1100, None), Some("Intro".into()));
    marks.open(Path::new("https://example.org/movie.mp4?token=private"));
    marks.save(Mark(2200, None), Some("Network".into()));
    assert!(marks.ticks.is_empty());
    assert_eq!(marks.files.len(), 1);
    drop(marks);
    let mut marks = load();
    marks.open(&movie);
    assert_eq!(&*marks.ticks, &[1100, 3200]);
    let at = Duration::from_millis;
    assert_eq!(marks.nearby(at(1200), 0.1).as_deref(), Some("Intro"));
    assert_eq!(marks.nearby(at(2800), 0.5).as_deref(), Some("Three"));
    assert!(marks.nearby(at(1300), 0.1).is_none());
    marks.save(Mark(1100, None), None);
    marks.save(Mark(3200, None), None);
    drop(marks);
    assert!(load().files.is_empty());
}

#[test]
fn rename_jump_and_remove_from_panel() {
    struct Harness(Bookmarks, Option<Action>);
    impl TreeView for Harness {
        #[component]
        fn show(&mut self, ui: &mut Ui<'_>) {
            let state = Snapshot {
                state: State::Paused,
                seekable: true,
                duration: Some(Duration::from_secs(60)),
                ..Default::default()
            };
            if let Some(action) = self.0.panel(ui, &state, 272.) {
                self.1 = Some(action);
            }
        }
    }
    let mut marks = Bookmarks::default();
    marks.open(&std::env::temp_dir().join("movie.mkv"));
    marks.save(Mark(8765, None), Some(String::new()));
    let mut app = plico_tree::TreeTester::new(Harness(marks, None));
    app.click("Edit");
    app.type_text("Opening");
    app.press_key("Enter");
    assert!(app.text_bounds("Opening").is_some());
    app.click("0:08.765");
    assert!(
        matches!(app.view().1,Some(Action::Seek{position,..}) if position==Duration::from_millis(8765))
    );
    app.click("Remove bookmark");
    assert!(app.view().0.ticks.is_empty());
    assert!(app.text_bounds("Opening").is_none());
}

#[test]
fn legacy_points_and_overlapping_loops_survive_independent_edits() {
    let root = tempfile::tempdir().unwrap();
    let dirs = plico_platform::app_dirs::AppDirectories::isolated(root.path(), root.path());
    let movie = root.path().join("movie.mkv");
    let legacy = BTreeMap::from([(movie.clone(), BTreeMap::from([(1234_u64, "Point")]))]);
    Preferences::new(&dirs).set(KEY, &legacy).unwrap();
    let load = || {
        let mut marks = Bookmarks::from_store(Preferences::new(&dirs));
        marks.open(&movie);
        marks
    };
    let mut marks = load();
    let short = Mark(1234, Some(2000));
    let long = Mark(1234, Some(3000));
    marks.save(long, Some("Long".into()));
    marks.save(short, Some("Short".into()));
    drop(marks);
    let mut marks = load();
    assert_eq!(&*marks.ticks, &[1234]);
    assert_eq!(marks.rows.len(), 3);
    assert_eq!(marks.files[&movie][&Mark(1234, None)], "Point");
    marks.save(Mark(1234, None), None);
    assert_eq!(
        marks.nearby(Duration::from_millis(1234), 0.).unwrap(),
        "Short · 0:01.234 – 0:02.000"
    );
    marks.save(short, None);
    drop(marks);
    let marks = load();
    assert_eq!(marks.files[&movie].len(), 1);
    assert_eq!(marks.files[&movie][&long], "Long");
}

#[test]
#[ignore = "tools/test-video.sh supplies a seekable clip"]
fn playlist_exact_loop_bookmark_reopens_paused_at_start() {
    use crate::{playback::Loop, view::tests::wait};
    let root = tempfile::tempdir().unwrap();
    let dirs = plico_platform::app_dirs::AppDirectories::isolated(root.path(), root.path());
    let movie = PathBuf::from(std::env::var_os("PLICO_TEST_RESTART").unwrap());
    let open = || {
        let mut view = PlayerView::default();
        view.bookmarks = Bookmarks::from_store(Preferences::new(&dirs));
        view.open(movie.clone(), Some((Duration::ZERO, false)));
        wait(&mut view, &mut |s| {
            s.frame.is_some() && s.state == State::Paused
        });
        assert!(view.apply(Action::Panel(Panel::Bookmarks)));
        view
    };
    let a = Duration::from_millis(1234);
    let b = Duration::from_millis(3359);
    let mut view = open();
    view.apply(Action::Tool(VideoTool::LoopRange(a, b)));
    wait(&mut view, &mut |s| s.region == Loop::Range(a, b));
    let mut app = plico_tree::TreeTester::new(view);
    app.click("Save loop");
    app.click("Edit");
    app.type_text("Chorus");
    app.press_key("Enter");
    drop(app);
    let mut app = plico_tree::TreeTester::new(open());
    app.frame();
    assert!(app.has_text("Chorus"));
    assert_eq!(
        app.view().playback.as_ref().unwrap().snapshot().region,
        Loop::Off
    );
    app.click("0:01.234 – 0:03.359");
    wait(app.view_mut(), &mut |s| {
        s.position == a && s.region == Loop::Range(a, b) && s.state == State::Paused
    });
    app.view_mut().apply(Action::Toggle);
    wait(app.view_mut(), &mut |s| {
        s.position > b - Duration::from_millis(400)
    });
    wait(app.view_mut(), &mut |s| {
        s.state == State::Playing && s.position >= a && s.position < a + Duration::from_millis(400)
    });
    app.click("Remove bookmark");
    assert!(app.view().bookmarks.ticks.is_empty());
    drop(app);
    assert!(open().bookmarks.ticks.is_empty());
}

#[test]
fn invalid_range_does_not_hide_other_bookmarks() {
    let root = tempfile::tempdir().unwrap();
    let dirs = plico_platform::app_dirs::AppDirectories::isolated(root.path(), root.path());
    let movie = root.path().join("movie.mkv");
    let entries = BTreeMap::from([("2-1", "Invalid"), ("100-200", "Loop"), ("50", "Point")]);
    let store = Preferences::new(&dirs);
    store
        .set(KEY, &BTreeMap::from([(movie.clone(), entries)]))
        .unwrap();
    let mut marks = Bookmarks::from_store(store);
    marks.open(&movie);
    assert_eq!(&*marks.ticks, &[50, 100]);
}

#[test]
fn locating_a_movie_copies_points_and_loops_without_overwriting_other_labels() {
    let dir = tempfile::tempdir().unwrap();
    let dirs = plico_platform::app_dirs::AppDirectories::isolated(dir.path(), dir.path());
    let load = || Bookmarks::from_store(Preferences::new(&dirs));
    let old = dir.path().join("old.mp4");
    let new = dir.path().join("new.mp4");
    let mut marks = load();
    let point = Mark(1234, None);
    let segment = Mark(1234, Some(2345));
    marks.open(&new);
    marks.save(point, Some("Existing".into()));
    marks.open(&old);
    marks.save(point, Some("Original".into()));
    marks.save(segment, Some("Intro".into()));
    marks.copy_to(&new);
    drop(marks);
    let mut marks = load();
    assert_eq!(marks.files[&old][&point], "Original");
    assert_eq!(marks.files[&new][&point], "Existing");
    assert_eq!(marks.files[&new][&segment], "Intro");
    marks.open(&new);
    assert_eq!(&*marks.ticks, &[1234]);
}
