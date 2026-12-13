use super::*;
use std::time::Instant;

fn summary(list: &mut Playlist, seconds: u64) -> String {
    list.durations.summary(
        &list.files,
        list.current,
        list.shuffle.as_ref(),
        Duration::from_secs(seconds),
        None,
    )
}

#[test]
fn totals_follow_reorder_shuffle_and_unknown_streams() {
    let mut list = Playlist::default();
    list.replace(vec!["a.mp4".into(), "b.mp4".into(), "c.mp4".into()]);
    for i in 0..3 {
        list.choose(i);
        list.observe_duration(Duration::from_secs(60 * (i as u64 + 1)));
    }
    list.choose(1);
    assert_eq!(summary(&mut list, 10), "6:00 total · 4:50 left");
    list.move_to(2, 0);
    assert_eq!(summary(&mut list, 10), "6:00 total · 1:50 left");
    list.toggle_shuffle();
    assert_eq!(summary(&mut list, 10), "6:00 total · 5:50 left");
    list.step(true);
    assert_eq!(summary(&mut list, 20), "6:00 total · 3:40 left");
    list.step(false);
    assert_eq!(summary(&mut list, 20), "6:00 total · 5:40 left");
    list.append(vec!["https://example.test/live".into()]);
    list.durations.values.insert(3, None);
    assert_eq!(summary(&mut list, 20), "6:00 known · 1 unknown");
    list.choose(3);
    list.observe_duration(Duration::from_secs(3600));
    assert_eq!(summary(&mut list, 20), "1:06:00 total · 1:03:40 left");
}

#[test]
fn stale_batches_cannot_update_a_new_queue() {
    let mut view = PlayerView::with_files(vec!["a.mp4".into(); BATCH * 3]);
    view.set_wake_callback(Arc::new(|| {}));
    view.schedule_durations();
    assert!(view.list.durations.reader.is_none());
    view.panel = Some(Panel::Playlist);
    view.schedule_durations();
    let cancel = view.list.durations.reader.as_ref().unwrap().cancel.clone();
    assert_eq!(view.list.durations.cursor, BATCH);
    view.edit_queue(0, Edit::Down);
    assert!(cancel.load(Ordering::Relaxed));
    view.schedule_durations();
    let cancel = view.list.durations.reader.as_ref().unwrap().cancel.clone();
    view.panel = None;
    view.schedule_durations();
    assert!(cancel.load(Ordering::Relaxed));
    view.list.replace(vec!["new.mp4".into()]);
    assert!(!view.poll_durations());
    assert!(view.list.durations.values.is_empty());
}

#[test]
#[ignore = "tools/test-video.sh generates a local 12s fixture"]
fn playlist_durations_local_only() {
    let file = PathBuf::from(std::env::var_os("PLICO_TEST_RESTART").unwrap());
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let mut paths = vec![file; BATCH + 1];
    paths.push(format!("http://{}/never.mp4", listener.local_addr().unwrap()).into());
    let mut view = PlayerView::with_files(paths);
    let (tx, rx) = mpsc::channel();
    view.set_wake_callback(Arc::new(move || {
        let _ = tx.send(());
    }));
    view.apply(Action::Panel(Panel::Playlist));
    let start = Instant::now();
    while view.list.durations.values.len() != BATCH + 2 {
        view.commit_declaration();
        rx.recv_timeout(Duration::from_secs(3)).unwrap();
        view.poll_updates();
        assert!(start.elapsed() < Duration::from_secs(5));
    }
    assert_eq!(summary(&mut view.list, 0), "3:24 known · 1 unknown");
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    view.edit_queue(BATCH + 1, Edit::Remove);
    assert_eq!(summary(&mut view.list, 4), "3:24 total · 3:20 left");
}

#[test]
fn remaining_time_uses_the_next_playable_resume_once() {
    let root = std::env::temp_dir();
    let a = root.join("a.mp4");
    let b = root.join("b.mp4");
    let c = root.join("c.mp4");
    let mut list = Playlist::default();
    list.replace(vec![a.clone(), b.clone(), b.clone(), a.clone(), c.clone()]);
    let sec = Duration::from_secs;
    for i in 0..5 {
        list.choose(i);
        list.observe_duration(sec(60));
    }
    list.choose(0);
    let mut history = crate::history::History::default();
    history.toggle();
    history.remember(&a, sec(35), sec(60), false);
    history.remember(&b, sec(20), sec(60), false);
    history.remember(&c, sec(80), sec(100), false);
    let left = |list: &mut Playlist, history: &crate::history::History, position| {
        list.durations.summary(
            &list.files,
            list.current,
            list.shuffle.as_ref(),
            sec(position),
            Some(history),
        )
    };
    // Do not count a checkpoint on the current file or a replacement that shrank.
    assert_eq!(left(&mut list, &history, 10), "5:00 total · 4:30 left");
    assert_eq!(left(&mut list, &history, 12), "5:00 total · 4:28 left");
    assert_eq!(summary(&mut list, 10), "5:00 total · 4:50 left");
    history.remember(&b, sec(25), sec(60), false);
    assert_eq!(left(&mut list, &history, 10), "5:00 total · 4:25 left");
    history.forget(&b, Some(&a));
    assert_eq!(left(&mut list, &history, 10), "5:00 total · 4:50 left");
    history.remember(&b, sec(20), sec(60), false);
    list.choose(4);
    assert_eq!(left(&mut list, &history, 10), "5:00 total · 0:50 left");
    list.toggle_shuffle();
    assert_eq!(left(&mut list, &history, 10), "5:00 total · 3:55 left");
    history.clear();
    assert_eq!(left(&mut list, &history, 10), "5:00 total · 4:50 left");
}

#[test]
#[ignore = "tools/test-video.sh generates a local 12s fixture"]
fn playlist_durations_follow_auto_resume_across_episode_change() {
    let file = PathBuf::from(std::env::var_os("PLICO_TEST_RESTART").unwrap());
    let dir = tempfile::tempdir().unwrap();
    let next = dir.path().join("next.mp4");
    std::fs::copy(&file, &next).unwrap();
    let mut view = PlayerView::default();
    view.history.toggle();
    view.settings.after_file = settings::AfterFile::PauseNext;
    view.list
        .replace(vec![file.clone(), next.clone(), next.clone()]);
    let duration = probe(&next).unwrap();
    let saved = Duration::from_secs(5);
    view.history.remember(&next, saved, duration, false);
    view.list
        .durations
        .values
        .extend((0..3).map(|i| (i, Some(duration))));
    let start = duration - Duration::from_secs(1);
    view.open(file, Some((start, false)));
    crate::view::tests::wait(&mut view, &mut |s| {
        s.frame.is_some() && s.state == State::Paused
    });
    let header = |view: &mut PlayerView| {
        let at = view.playback.as_ref().unwrap().snapshot().position;
        let list = &mut view.list;
        list.durations.summary(
            &list.files,
            list.current,
            list.shuffle.as_ref(),
            at,
            view.settings.resume.then_some(&view.history),
        )
    };
    assert_eq!(header(&mut view), "0:36 total · 0:20 left");
    view.apply(Action::Toggle);
    crate::view::tests::wait(&mut view, &mut |s| {
        s.frame.is_some() && s.state == State::Paused && s.position == saved
    });
    assert_eq!(view.list.current, 1);
    assert_eq!(header(&mut view), "0:36 total · 0:19 left");
}
