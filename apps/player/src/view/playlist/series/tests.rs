use super::*;

#[test]
fn series_names_and_non_episodes() {
    for (file, title, season, number) in [
        ("Show.S01E02.Hello.mkv", "Show", Some(1), 2),
        ("Show s1 e10.mp4", "Show", Some(1), 10),
        ("The Show - EP09.mp4", "The Show", None, 9),
        ("剧名第02集 旅行.MKV", "剧名", None, 2),
        ("番組 第12話.mkv", "番組", None, 12),
        (
            "[Subs] Title - 01 [1080p][HEVC].mkv",
            "[Subs] Title",
            None,
            1,
        ),
        ("Show [23].mp4", "Show", None, 23),
        ("Show.3.webm", "Show", None, 3),
    ] {
        assert_eq!(
            episode(Path::new(file)),
            Some(Episode {
                title,
                season,
                number
            }),
            "{file}"
        );
    }
    for file in [
        "Show.S01E01.trailer.mkv",
        "The Film 2024.mp4",
        "Show 1080p.mp4",
        "Show 01.mp3",
        "Show.01.srt",
        "01.mkv",
        "Show E01a.mkv",
        "片名 第03集 花絮.mkv",
        "Show.S01E02.Sample.MP4",
        ".Show 01.mp4",
        "Show.00.mkv",
        "Film[720].mp4",
    ] {
        assert!(episode(Path::new(file)).is_none(), "{file}");
    }
}

#[test]
fn sorted_queue_keeps_selected_encode_and_only_its_season() {
    let dir = tempfile::tempdir().unwrap();
    let path = |s: &str| dir.path().join(s);
    for name in [
        "Show.S01E01.mkv",
        "Show.S01E2.mkv",
        "Show.S01E02.webm",
        "Show.S01E10.mp4",
        "Show.S01E10.mkv",
        "Show.S02E03.mkv",
        "Other.S01E03.mkv",
        "Show.S01E03.preview.mp4",
    ] {
        std::fs::write(path(name), []).unwrap();
    }
    std::fs::create_dir(path("Show.S01E04.mp4")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(path("Show.S01E01.mkv"), path("Show.S01E05.mp4")).unwrap();
    let selected = path("Show.S01E2.mkv");
    let result = siblings(&selected, &AtomicBool::new(false)).unwrap();
    assert_eq!(result.current, 1);
    assert_eq!(
        result.files,
        [
            path("Show.S01E01.mkv"),
            selected.clone(),
            path("Show.S01E10.mkv")
        ]
    );
    assert!(siblings(&selected, &AtomicBool::new(true)).is_none());
}

#[test]
fn explicit_queues_and_edits_win_over_discovery() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("Show 2.mp4");
    let other = dir.path().join("Show 3.mp4");
    let mut view = PlayerView::with_files(vec![file.clone()]);
    view.discover_series();
    assert!(view.series_scan.is_none());
    view.settings.auto_series = true;
    view.discover_series();
    assert!(view.series_scan.is_some());
    view.apply(Action::Edit(0, Edit::Keep));
    assert!(view.series_scan.is_none());
    view.list.append(vec![other]);
    view.discover_series();
    assert!(view.series_scan.is_none());
    view.list
        .replace(vec!["https://example.org/Show.02.mp4".into()]);
    view.discover_series();
    assert!(view.series_scan.is_none());
}

#[test]
#[ignore = "tools/test-video.sh supplies the one-second fixture"]
fn series_plays_from_middle_and_respects_explicit_lists() {
    let src = PathBuf::from(std::env::var_os("PLICO_TEST_VIDEO").unwrap());
    let root = tempfile::tempdir().unwrap();
    let paths = [1, 2, 10].map(|n| root.path().join(format!("Show.S1E{n}.mp4")));
    for path in &paths {
        std::fs::copy(&src, path).unwrap();
    }
    let mut view = PlayerView::with_files(vec![paths[1].clone()]);
    view.settings.auto_series = true;
    view.set_gpu_context(None);
    let start = std::time::Instant::now();
    let mut observed = vec![];
    loop {
        view.poll_updates();
        assert!(start.elapsed() < Duration::from_secs(12));
        let state = view.playback.as_ref().unwrap().snapshot();
        assert_ne!(state.state, State::Failed, "{:?}", state.error);
        if state.frame.is_some() {
            let path = view.path.clone().unwrap();
            if observed.last() != Some(&path) {
                observed.push(path);
            }
        }
        if state.state == State::Ended && view.series_scan.is_none() {
            break;
        }
        std::thread::sleep(Duration::from_millis(6));
    }
    assert_eq!(observed, paths[1..]);
    assert_eq!(view.list.files, paths);
    assert_eq!(view.list.current, 2);
    let list = root.path().join("explicit.m3u8");
    files::save(&list, &paths[1..2].to_vec().into()).unwrap();
    view.accept_files(vec![list], false);
    while view.queue_task.is_some() {
        view.poll_updates();
        assert!(start.elapsed() < Duration::from_secs(14));
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(view.series_scan.is_none());
    assert_eq!(view.list.files, paths[1..2]);
}

#[test]
fn discovery_moves_local_overrides_with_the_playing_episode() {
    let files = [1, 2, 3].map(|i| PathBuf::from(format!("Show {i}.mp4")));
    let mut view = PlayerView::with_files(vec![files[1].clone()]);
    view.settings.auto_series = true;
    let (tx, rx) = mpsc::channel();
    view.series_scan = Some(Scan {
        cancel: Arc::new(AtomicBool::new(false)),
        rx,
    });
    let picture = crate::playback::VideoSettings {
        turns: 1,
        ..Default::default()
    };
    view.list.remember_picture(picture);
    let sub = Attachment::primary(PathBuf::from("manual.srt"));
    view.list.remember_subtitles(vec![sub.clone()]);
    tx.send(Some(Queue {
        files: files.into(),
        current: 1,
    }))
    .unwrap();
    assert!(view.poll_series());
    assert_eq!(view.list.current, 1);
    assert!(view.list.current_picture() == picture);
    assert_eq!(view.list.current_subtitles(), [sub]);
    view.list.choose(0);
    assert!(view.list.current_picture() == Default::default());
    assert!(view.list.current_subtitles().is_empty());
}
