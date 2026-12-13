use super::*;

#[test]
fn roundtrip_is_sorted_local_and_file_specific() {
    let root = tempfile::tempdir().unwrap();
    let dirs = plico_platform::app_dirs::AppDirectories::isolated(root.path(), root.path());
    let load = || Bookmarks::from_store(Preferences::new(&dirs));
    let movie = root.path().join("电影.mkv");
    let mut marks = load();
    marks.open(&movie);
    marks.save(3200, Some(" Three ".into()));
    marks.save(1100, Some("One".into()));
    marks.save(1100, Some("Intro".into()));
    marks.open(Path::new("https://example.org/movie.mp4?token=private"));
    marks.save(2200, Some("Network".into()));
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
    marks.save(1100, None);
    marks.save(3200, None);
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
    marks.save(8765, Some(String::new()));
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
