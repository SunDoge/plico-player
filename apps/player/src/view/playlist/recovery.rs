use super::*;
use std::time::Instant;

fn until(view: &mut PlayerView, expected: usize, state: State) {
    let start = Instant::now();
    loop {
        view.poll_updates();
        let snapshot = view.playback.as_ref().unwrap().snapshot();
        if view.list.current == expected && snapshot.state == state {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(6),
            "item {}: {:?}, {:?}",
            view.list.current,
            snapshot.state,
            snapshot.error
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn unreadable_files_do_not_spin_on_repeat_all() {
    let dir = tempfile::tempdir().unwrap();
    let mut view = PlayerView::with_files(
        (0..3)
            .map(|i| dir.path().join(format!("{i}.mp4")))
            .collect(),
    );
    view.settings.skip_unreadable = true;
    view.list.repeat = Repeat::All;
    view.advance_playlist(true);
    until(&mut view, 0, State::Failed);
    assert_eq!(view.auto_skips_left, 0);
    assert_eq!(view.input_epoch, 3);
    assert_eq!(view.list.files.len(), 3);
}

#[test]
fn failure_recovery_requires_an_automatic_local_input_error() {
    let mut view = PlayerView::with_files(vec!["bad.mp4".into(), "next.mp4".into()]);
    assert!(!view.settings.skip_unreadable);
    view.settings.skip_unreadable = true;
    view.path = Some(view.list.files[0].clone());
    let mut error = Snapshot {
        state: State::Failed,
        input_open_failed: true,
        ..Default::default()
    };
    view.skip_unreadable(&error);
    assert_eq!(view.list.current, 0);
    view.auto_skips_left = 1;
    error.input_open_failed = false;
    view.skip_unreadable(&error);
    assert_eq!(view.list.current, 0);
    view.auto_skips_left = 1;
    view.list.files[0] = "https://example.invalid/stream".into();
    view.path = Some(view.list.files[0].clone());
    error.input_open_failed = true;
    view.skip_unreadable(&error);
    assert_eq!(view.list.current, 0);
    assert!(view.playback.is_none());
}

#[test]
#[ignore = "tools/test-video.sh supplies PLICO_TEST_VIDEO"]
fn playlist_advances_over_missing_and_broken_files_only_on_automatic_open() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("gone.mp4");
    let broken = dir.path().join("broken.mp4");
    std::fs::write(&broken, b"not media").unwrap();
    let file = PathBuf::from(std::env::var_os("PLICO_TEST_VIDEO").unwrap());
    let files = vec![file.clone(), missing, broken, file];
    let mut view = PlayerView::with_files(files.clone());
    view.settings.after_file = settings::AfterFile::PauseNext;
    view.settings.skip_unreadable = true;
    view.set_gpu_context(None);
    until(&mut view, 3, State::Paused);
    assert_eq!(view.list.files, files);
    assert!(!view.playback.as_ref().unwrap().snapshot().wants_playback);
    view.select(1);
    until(&mut view, 1, State::Failed);
    view.poll_updates();
    assert_eq!(view.list.current, 1);
    view.settings.after_file = settings::AfterFile::PlayNext;
    view.select(0);
    until(&mut view, 3, State::Playing);
}
