use super::*;

#[test]
fn navigation_groups_overlaps_and_honors_offsets_and_filters() {
    let mut t = Index::default();
    for (ms, text) in [
        (200, "Intro"),
        (1000, "English"),
        (1000, "中文"),
        (1100, "Ending"),
    ] {
        Arc::get_mut(&mut t.cues).unwrap().push(Cue {
            picture: false,
            start: Duration::from_millis(ms),
            end: Duration::from_secs(2),
            text: text.into(),
        });
    }
    let delay = -300;
    let ms = Duration::from_millis;
    assert_eq!(t.adjacent(ms(0), true, delay, None, false), Some(ms(700)));
    assert_eq!(t.adjacent(ms(700), true, delay, None, false), Some(ms(800)));
    assert_eq!(
        t.adjacent(ms(800), false, delay, None, false),
        Some(ms(700))
    );
    assert_eq!(t.adjacent(ms(700), false, delay, None, false), Some(ms(0)));
    assert_eq!(t.adjacent(ms(0), false, delay, None, false), None);
    t.query = "中".into();
    t.filter();
    assert_eq!(t.matches, [2]);
    assert_eq!(t.adjacent(ms(700), true, delay, None, true), None);
    t.query = "EN".into();
    t.filter();
    assert_eq!(t.matches, [1, 3]);
}

#[test]
#[ignore = "run tools/test-tracks.sh"]
fn subtitle_navigation_real_files() {
    let file = PathBuf::from(std::env::var_os("PLICO_TEST_TRACKS").unwrap());
    let mut view = PlayerView::default();
    let ms = Duration::from_millis;
    let wait = |view: &mut PlayerView, ready: &dyn Fn(&Snapshot) -> bool| {
        let start = std::time::Instant::now();
        loop {
            view.poll_updates();
            let s = view.playback.as_ref().unwrap().snapshot();
            assert!(s.error.is_none(), "{:?}", s.error);
            if s.state == State::Paused && s.frame.is_some() && ready(&s) {
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "{:?} {:?} {:?} {:?}",
                s.position,
                s.primary.track,
                s.primary.caption,
                view.transcript.indices[0].matches.len()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    view.open(file.with_file_name("silent.mkv"), Some((ms(2000), false)));
    wait(&mut view, &|_| true);
    view.apply(Action::Subtitle(crate::subtitles::Lane::Primary, Some(0)));
    view.apply(Action::Delay(crate::subtitles::Lane::Primary, Some(250)));
    wait(&mut view, &|s| {
        s.primary.delay_ms == 250 && s.primary.track == Some(0)
    });
    let step = |view: &mut PlayerView, key| {
        assert!(view.on_unhandled_key(
            &KeyEvent::logical(plico::KeyPhase::Down, key, Modifiers::SHIFT),
            Duration::ZERO
        ))
    };
    step(&mut view, "ArrowRight");
    wait(&mut view, &|s| {
        s.position == ms(5250) && s.primary.caption.as_deref() == Some("Second chapter")
    });
    assert_eq!(view.transcript.indices[0].matches, [0, 1]);
    step(&mut view, "ArrowLeft");
    wait(&mut view, &|s| {
        s.position == ms(1250) && s.primary.caption.as_deref() == Some("First line, test\n字幕测试")
    });
    view.apply(Action::Open(vec![file.with_file_name("cues.srt")]));
    view.apply(Action::Delay(crate::subtitles::Lane::Primary, Some(-500)));
    wait(&mut view, &|s| {
        s.primary.delay_ms == -250 && s.primary.track == Some(1)
    });
    step(&mut view, "ArrowRight");
    wait(&mut view, &|s| {
        s.position == ms(4750) && s.primary.caption.as_deref() == Some("Second chapter")
    });
    // The same media has one embedded track and one external track. Put
    // them on distinct timelines, then step while paused on each lane.
    view.apply(Action::Subtitle(Lane::Primary, Some(0)));
    wait(&mut view, &|s| s.primary.track == Some(0));
    view.apply(Action::Subtitle(Lane::Secondary, Some(1)));
    view.apply(Action::Delay(Lane::Secondary, Some(750)));
    wait(&mut view, &|s| {
        s.secondary.delay_ms == 750 && s.secondary.track == Some(1)
    });
    view.apply(Action::Browse(Lane::Secondary));
    step(&mut view, "ArrowRight");
    wait(&mut view, &|s| {
        s.position == ms(5750) && s.secondary.caption.as_deref() == Some("Second chapter")
    });
    assert_eq!(view.transcript.indices[1].matches, [0, 1]);
    view.apply(Action::Browse(Lane::Primary));
    step(&mut view, "ArrowLeft");
    wait(&mut view, &|s| s.position == ms(4750));
    assert_eq!(view.transcript.indices[0].matches, [0, 1]);
    // Synchronize the external track without moving the paused video or
    // disturbing the embedded caption. A queued adjustment must not accumulate.
    let revision = view
        .playback
        .as_ref()
        .unwrap()
        .snapshot()
        .secondary
        .revision;
    view.apply(Action::Delay(Lane::Secondary, Some(100)));
    view.apply(Action::SyncSubtitle {
        lane: Lane::Secondary,
        revision,
        delay_ms: 3750,
    });
    wait(&mut view, &|s| {
        s.position == ms(4750)
            && s.primary.delay_ms == -250
            && s.primary.caption.as_deref() == Some("Second chapter")
            && s.secondary.delay_ms == 3750
            && s.secondary
                .caption
                .as_deref()
                .is_some_and(|t| t.starts_with("First line"))
    });
    view.apply(Action::SyncSubtitle {
        lane: Lane::Secondary,
        revision,
        delay_ms: 750,
    });
    view.apply(Action::SyncSubtitle {
        lane: Lane::Secondary,
        revision: revision.wrapping_sub(1),
        delay_ms: 2000,
    });
    view.apply(Action::Subtitle(Lane::Primary, None));
    wait(&mut view, &|s| s.primary.track.is_none());
    assert!(view.on_unhandled_key(
        &KeyEvent::logical(plico::KeyPhase::Down, "x", Modifiers::empty()),
        Duration::ZERO
    ));
    wait(&mut view, &|s| {
        s.secondary.delay_ms == 850 && s.primary.delay_ms == -250
    });
    step(&mut view, "ArrowRight");
    wait(&mut view, &|s| s.position == ms(5850));
    view.apply(Action::Subtitle(Lane::Secondary, None));
    wait(&mut view, &|s| !s.has_subtitles());
    view.apply(Action::Subtitle(Lane::Primary, Some(0)));
    wait(&mut view, &|s| s.primary.track == Some(0));
    step(&mut view, "ArrowLeft");
    view.open(file.with_file_name("silent.mkv"), Some((ms(2000), false)));
    wait(&mut view, &|s| s.position == ms(2000));
    assert!(
        view.transcript
            .indices
            .iter()
            .all(|idx| matches!(idx.scan, Scan::Idle) && idx.cues.is_empty())
    );
}

#[test]
fn search_panel_jumps_to_the_filtered_timestamp() {
    struct Harness {
        panel: Transcript,
        target: Option<Duration>,
        synced: Option<(Lane, i32)>,
        export: Option<Srt>,
    }
    impl TreeView for Harness {
        #[component]
        fn show(&mut self, ui: &mut Ui<'_>) {
            let state = Snapshot {
                seekable: true,
                duration: Some(Duration::from_secs(999)),
                primary: crate::subtitles::Subtitle {
                    track: Some(0),
                    delay_ms: 200,
                    ..Default::default()
                },
                secondary: crate::subtitles::Subtitle {
                    track: Some(1),
                    delay_ms: -450,
                    ..Default::default()
                },
                ..Default::default()
            };
            match self.panel.panel(ui, &state, 272.) {
                Some(Action::Seek { position, .. }) => self.target = Some(position),
                Some(Action::SaveSubtitles(track)) => self.export = Some(track),
                Some(Action::SyncSubtitle { lane, delay_ms, .. }) => {
                    self.synced = Some((lane, delay_ms))
                }
                Some(Action::Browse(lane)) => self.panel.select(lane),
                _ => {}
            }
        }
    }
    let mut panel = Transcript::default();
    let index = &mut panel.indices[0];
    index.scan = Scan::Ready;
    for i in 0..1000 {
        Arc::get_mut(&mut index.cues).unwrap().push(Cue {
            picture: false,
            start: Duration::from_secs(i),
            end: Duration::from_secs(i + 1),
            text: format!("Subtitle {i}").into(),
        });
    }
    index.filter();
    let index = &mut panel.indices[1];
    index.scan = Scan::Ready;
    Arc::get_mut(&mut index.cues).unwrap().push(Cue {
        picture: false,
        start: Duration::from_secs(3),
        end: Duration::from_secs(4),
        text: "Translation".into(),
    });
    index.filter();
    let mut app = plico_tree::TreeTester::new(Harness {
        panel,
        target: None,
        synced: None,
        export: None,
    });
    assert!(app.has_text("Subtitle 0"));
    assert!(!app.has_text("Subtitle 998"));
    app.focus_input("Search subtitles");
    app.type_text("TITLE 998");
    assert!(app.has_text("Subtitle 998"));
    assert!(app.has_text("1 result"));
    app.press_key("Enter");
    assert_eq!(app.view().target, Some(Duration::from_millis(998200)));
    app.view_mut().target = None;
    app.click("Subtitle 998");
    assert_eq!(app.view().target, Some(Duration::from_millis(998200)));

    app.click("SRT…");
    let export = app.view_mut().export.take().unwrap();
    assert_eq!(export.cues.len(), 1000);
    assert_eq!(export.delay, 200);
    app.click("Secondary");
    app.frame();
    assert!(app.has_text("Translation"));
    app.view_mut().target = None;
    app.click("Sync");
    assert_eq!(app.view().synced, Some((Lane::Secondary, -3000)));
    assert!(app.view().target.is_none());
    app.click("Reset");
    assert_eq!(app.view().synced, Some((Lane::Secondary, 0)));
    app.click("Translation");
    assert_eq!(app.view().target, Some(Duration::from_millis(2550)));
    app.click("Primary");
    app.frame();
    assert!(app.has_text("Subtitle 998"));
    assert!(app.has_text("1 result"));
    app.view_mut().target = None;
    app.focus_input("Search subtitles");
    app.press_key("Backspace");
    app.type_text("9");
    assert!(app.has_text("Subtitle 999"));
    app.press_key("Enter");
    assert!(app.view().target.is_none());
}

#[test]
fn replacing_one_track_discards_its_pending_jump_and_stale_index_only() {
    let mut state = Snapshot::default();
    state.primary.track = Some(0);
    state.secondary.track = Some(1);
    let mut browser = Transcript::default();
    for index in &mut browser.indices {
        index.scan = Scan::Ready;
        index.query = "keep".into();
    }
    let token = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel();
    tx.send(Ok(vec![])).unwrap();
    browser.indices[1].scan = Scan::Reading(Job {
        worker: std::thread::spawn(|| {}),
        rx,
        cancel: token.clone(),
    });
    browser.select(Lane::Secondary);
    browser.step(&state, Duration::ZERO, true);
    state.secondary.revision += 1;
    let mut stopping = Vec::new();
    browser.sync(&state, &mut stopping);
    assert!(token.load(Ordering::Relaxed));
    stopping.pop().unwrap().join().unwrap();
    assert!(browser.pending.is_none());
    assert!(browser.indices[1].query.is_empty());
    assert_eq!(browser.indices[0].query, "keep");
}

#[test]
#[ignore = "run tools/test-tracks.sh"]
fn subtitle_navigation_real_files_redecode() {
    let file = PathBuf::from(std::env::var_os("PLICO_TEST_TRACKS").unwrap());
    let dir = tempfile::tempdir().unwrap();
    let sidecar = dir.path().join("legacy.srt");
    let text = "这是一部关于海洋的纪录片，欢迎大家收看。";
    let srt = format!("1\n00:00:01,000 --> 00:00:04,000\n{text}\n\n");
    let (bytes, _, _) = encoding_rs::GBK.encode(&srt);
    std::fs::write(&sidecar, &bytes).unwrap();
    let mut view = PlayerView::default();
    let at = Duration::from_secs(2);
    view.open(file.with_file_name("silent.mkv"), Some((at, false)));
    let wait = |view: &mut PlayerView, ready: &dyn Fn(&Snapshot, &Index) -> bool| {
        let start = std::time::Instant::now();
        loop {
            view.poll_updates();
            let s = view.playback.as_ref().unwrap().snapshot();
            if s.state == State::Paused
                && s.frame.is_some()
                && ready(&s, &view.transcript.indices[0])
            {
                assert_eq!(s.position, at);
                return s;
            }
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "{:?} {:?}",
                s.error,
                s.primary.caption
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    wait(&mut view, &|_, _| true);
    view.apply(Action::Subtitle(Lane::Secondary, Some(0)));
    view.apply(Action::Open(vec![sidecar.clone()]));
    view.apply(Action::Delay(Lane::Primary, Some(100)));
    wait(&mut view, &|s, _| {
        s.primary.track == Some(1) && s.secondary.caption.is_some()
    });
    view.apply(Action::Browse(Lane::Primary));
    for charset in [
        Some(encoding_rs::WINDOWS_1252),
        Some(encoding_rs::GB18030),
        None,
    ] {
        view.apply(Action::Charset(Lane::Primary, 1, charset));
        let s = wait(&mut view, &|s, index| {
            s.tracks.subtitles[1].charset == charset
                && s.primary.caption.is_some()
                && index.revision == s.primary.revision
                && matches!(index.scan, Scan::Ready)
        });
        let displayed = s.primary.caption.unwrap();
        assert_eq!(displayed, view.transcript.indices[0].cues[0].text);
        assert_eq!(
            &*displayed == text,
            charset != Some(encoding_rs::WINDOWS_1252)
        );
        assert_eq!(s.primary.delay_ms, 100);
        assert_eq!(
            s.secondary.caption.as_deref(),
            Some("First line, test\n字幕测试")
        );
    }
    std::fs::remove_file(sidecar).unwrap();
    view.apply(Action::Charset(
        Lane::Primary,
        1,
        Some(encoding_rs::GB18030),
    ));
    let s = wait(&mut view, &|s, _| s.error.is_some());
    assert_eq!(s.primary.caption.as_deref(), Some(text));
    assert_eq!(s.tracks.subtitles[1].charset, None);
}

#[test]
fn synchronization_never_rounds_a_line_into_the_future_or_clamps_distant_cues() {
    use crate::subtitles::Subtitle;
    let at = Duration::from_secs(90);
    let fraction = Duration::from_micros(500);
    assert_eq!(Subtitle::sync_offset(at, at + fraction), Some(-1));
    assert_eq!(Subtitle::sync_offset(at, at - fraction), Some(0));
    for (seconds, expected) in [
        (30, Some(60000)),
        (150, Some(-60000)),
        (29, None),
        (151, None),
    ] {
        assert_eq!(
            Subtitle::sync_offset(at, Duration::from_secs(seconds)),
            expected
        );
    }
}
