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
    let delay = Timing::default().adjusted(Some(-300));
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
        s.primary.timing.delay_ms == 250 && s.primary.track == Some(0)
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
    let revision = view.playback.as_ref().unwrap().snapshot().primary.revision;
    let timing = Timing::fit(
        Mark {
            cue: ms(1000),
            media: ms(1650),
        },
        Mark {
            cue: ms(5000),
            media: ms(6250),
        },
    )
    .unwrap();
    view.apply(Action::SyncSubtitle {
        lane: Lane::Primary,
        revision,
        timing,
    });
    wait(&mut view, &|s| {
        s.position == ms(1250) && s.primary.caption.is_none() && s.primary.timing == timing
    });
    step(&mut view, "ArrowRight");
    wait(&mut view, &|s| {
        s.position == ms(1650) && s.primary.caption.as_deref() == Some("First line, test\n字幕测试")
    });
    step(&mut view, "ArrowRight");
    wait(&mut view, &|s| {
        s.position == ms(6250) && s.primary.caption.as_deref() == Some("Second chapter")
    });
    view.apply(Action::SyncSubtitle {
        lane: Lane::Primary,
        revision,
        timing: Timing::default().adjusted(Some(250)),
    });
    wait(&mut view, &|s| s.primary.timing.delay_ms == 250);
    step(&mut view, "ArrowLeft");
    wait(&mut view, &|s| s.position == ms(5250));
    step(&mut view, "ArrowLeft");
    wait(&mut view, &|s| s.position == ms(1250));
    view.apply(Action::Open(vec![file.with_file_name("cues.srt")]));
    view.apply(Action::Delay(crate::subtitles::Lane::Primary, Some(-500)));
    wait(&mut view, &|s| {
        s.primary.timing.delay_ms == -250 && s.primary.track == Some(1)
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
        s.secondary.timing.delay_ms == 750 && s.secondary.track == Some(1)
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
        timing: Timing::default().adjusted(Some(3750)),
    });
    wait(&mut view, &|s| {
        s.position == ms(4750)
            && s.primary.timing.delay_ms == -250
            && s.primary.caption.as_deref() == Some("Second chapter")
            && s.secondary.timing.delay_ms == 3750
            && s.secondary
                .caption
                .as_deref()
                .is_some_and(|t| t.starts_with("First line"))
    });
    // Swap a live external reader with an embedded one while paused.
    let external = view.transcript.indices[1].cues.clone();
    view.transcript.indices[1].query = "first".into();
    view.transcript.indices[1].filter();
    view.apply(Action::SwapSubtitles);
    view.apply(Action::SyncSubtitle {
        lane: Lane::Secondary,
        revision,
        timing: Timing::default().adjusted(Some(1200)),
    });
    wait(&mut view, &|s| {
        s.position == ms(4750)
            && s.primary.revision == revision
            && s.primary.track == Some(1)
            && s.primary.timing.delay_ms == 3750
            && s.primary
                .caption
                .as_deref()
                .is_some_and(|t| t.starts_with("First line"))
            && s.secondary.track == Some(0)
            && s.secondary.timing.delay_ms == -250
            && s.secondary.caption.as_deref() == Some("Second chapter")
    });
    view.poll_transcript();
    assert!(Arc::ptr_eq(&external, &view.transcript.indices[0].cues));
    assert_eq!(view.transcript.indices[0].query, "first");
    assert_eq!(view.transcript.indices[0].matches, [0]);
    view.apply(Action::SwapSubtitles);
    wait(&mut view, &|s| {
        s.position == ms(4750)
            && s.secondary.revision == revision
            && s.primary.timing.delay_ms == -250
    });
    view.poll_transcript();
    assert!(Arc::ptr_eq(&external, &view.transcript.indices[1].cues));
    view.apply(Action::SyncSubtitle {
        lane: Lane::Secondary,
        revision,
        timing: Timing::default().adjusted(Some(750)),
    });
    view.apply(Action::SyncSubtitle {
        lane: Lane::Secondary,
        revision: revision.wrapping_sub(1),
        timing: Timing::default().adjusted(Some(2000)),
    });
    view.apply(Action::Subtitle(Lane::Primary, None));
    wait(&mut view, &|s| s.primary.track.is_none());
    assert!(view.on_unhandled_key(
        &KeyEvent::logical(plico::KeyPhase::Down, "x", Modifiers::empty()),
        Duration::ZERO
    ));
    wait(&mut view, &|s| {
        s.secondary.timing.delay_ms == 850 && s.primary.timing.delay_ms == -250
    });
    step(&mut view, "ArrowRight");
    wait(&mut view, &|s| s.position == ms(5850));
    let cue = &view.transcript.indices[1].cues[0];
    let (a, b) =
        panel::loop_range(cue, Timing::default().adjusted(Some(850)), Some(ms(16000))).unwrap();
    assert_eq!((a, b), (ms(1850), ms(4850)));
    view.apply(Action::Tool(VideoTool::LoopRange(a, b)));
    wait(&mut view, &|s| {
        s.position == a && s.region == crate::playback::Loop::Range(a, b)
    });
    view.apply(Action::Seek {
        position: b - ms(120),
        now: Duration::ZERO,
    });
    wait(&mut view, &|s| s.position == b - ms(120));
    view.apply(Action::SetPlaying(true));
    let started = std::time::Instant::now();
    loop {
        view.poll_updates();
        let s = view.playback.as_ref().unwrap().snapshot();
        if s.position >= a && s.position < a + ms(500) && s.state == State::Playing {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "{:?}",
            s.position
        );
        std::thread::sleep(ms(5));
    }
    view.apply(Action::SetPlaying(false));
    view.apply(Action::Tool(VideoTool::ClearLoop));
    wait(&mut view, &|s| s.region == crate::playback::Loop::Off);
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
        region: crate::playback::Loop,
    }
    impl TreeView for Harness {
        #[component]
        fn show(&mut self, ui: &mut Ui<'_>) {
            let state = Snapshot {
                seekable: true,
                duration: Some(Duration::from_secs(999)),
                region: self.region,
                primary: crate::subtitles::Subtitle {
                    track: Some(0),
                    timing: Timing::default().adjusted(Some(200)),
                    ..Default::default()
                },
                secondary: crate::subtitles::Subtitle {
                    track: Some(1),
                    timing: Timing::default().adjusted(Some(-450)),
                    ..Default::default()
                },
                ..Default::default()
            };
            match self.panel.panel(ui, &state, 272.) {
                Some(Action::Seek { position, .. }) => self.target = Some(position),
                Some(Action::Tool(VideoTool::LoopRange(a, b))) => {
                    self.region = crate::playback::Loop::Range(a, b)
                }
                Some(Action::Tool(VideoTool::ClearLoop)) => {
                    self.region = crate::playback::Loop::Off
                }
                Some(Action::SaveSubtitles(track)) => self.export = Some(track),
                Some(Action::SyncSubtitle { lane, timing, .. }) => {
                    self.synced = Some((lane, timing.delay_ms))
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
        region: crate::playback::Loop::Off,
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

    let ms = Duration::from_millis;
    app.click("Loop subtitle");
    assert_eq!(
        app.view().region,
        crate::playback::Loop::Range(ms(998200), ms(999000))
    );
    app.frame();
    app.click("Clear subtitle loop");
    assert_eq!(app.view().region, crate::playback::Loop::Off);
    app.click("SRT…");
    let export = app.view_mut().export.take().unwrap();
    assert_eq!(export.cues.len(), 1000);
    assert_eq!(export.timing.delay_ms, 200);
    app.click("Secondary");
    app.frame();
    assert!(app.has_text("Translation"));
    app.view_mut().target = None;
    app.click("Sync");
    assert_eq!(app.view().synced, Some((Lane::Secondary, -3000)));
    assert!(app.view().target.is_none());
    app.click("Reset");
    assert_eq!(app.view().synced, Some((Lane::Secondary, 0)));
    app.click("Loop subtitle");
    assert_eq!(
        app.view().region,
        crate::playback::Loop::Range(ms(2550), ms(3550))
    );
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
    tx.send(Ok(crate::ffmpeg::Indexed {
        cues: vec![],
        script: None,
    }))
    .unwrap();
    browser.indices[1].scan = Scan::Reading(Job {
        network: None,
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
        assert_eq!(s.primary.timing.delay_ms, 100);
        assert_eq!(
            s.secondary.caption.as_deref(),
            Some("First line, test\n字幕测试")
        );
    }
    std::fs::remove_file(&sidecar).unwrap();
    view.apply(Action::Charset(
        Lane::Primary,
        1,
        Some(encoding_rs::GB18030),
    ));
    let s = wait(&mut view, &|s, _| s.error.is_some());
    assert_eq!(s.primary.caption.as_deref(), Some(text));
    assert_eq!(s.tracks.subtitles[1].charset, None);
    let original = s.primary.revision;
    let secondary = s.secondary.revision;
    let index = &mut view.transcript.indices[0];
    index.query = "updated".into();
    index.filter();
    assert!(index.matches.is_empty());

    let updated = srt.replace(text, "Updated line");
    std::fs::write(&sidecar, updated).unwrap();
    view.apply(Action::ReloadSubtitle(Lane::Primary, original));
    let s = wait(&mut view, &|s, index| {
        s.primary.revision != original
            && index.revision == s.primary.revision
            && matches!(index.scan, Scan::Ready)
    });
    assert!(s.error.is_none());
    assert_eq!(s.primary.caption.as_deref(), Some("Updated line"));
    assert_eq!(s.primary.timing.delay_ms, 100);
    assert_eq!(s.secondary.revision, secondary);
    assert_eq!(s.tracks.subtitles.len(), 2);
    let index = &view.transcript.indices[0];
    assert_eq!(index.query, "updated");
    assert_eq!(index.matches, [0]);
    let cues = index.cues.clone();
    let revision = s.primary.revision;
    std::fs::remove_file(&sidecar).unwrap();
    view.apply(Action::ReloadSubtitle(Lane::Primary, revision));
    let s = wait(&mut view, &|s, _| s.error.is_some());
    assert_eq!(s.primary.revision, revision);
    assert_eq!(s.primary.caption.as_deref(), Some("Updated line"));
    assert!(Arc::ptr_eq(&cues, &view.transcript.indices[0].cues));
}

#[test]
fn synchronization_never_rounds_a_line_into_the_future_or_clamps_distant_cues() {
    let at = Duration::from_secs(90);
    let offset = |cue| {
        Timing::default()
            .align(Mark { cue, media: at })
            .map(|t| t.delay_ms)
    };
    let fraction = Duration::from_micros(500);
    assert_eq!(offset(at + fraction), Some(-1));
    assert_eq!(offset(at - fraction), Some(0));
    for (seconds, expected) in [
        (30, Some(60000)),
        (150, Some(-60000)),
        (29, None),
        (151, None),
    ] {
        assert_eq!(offset(Duration::from_secs(seconds)), expected);
    }
}

#[test]
fn loop_only_the_visible_part_of_a_subtitle() {
    let ms = Duration::from_millis;
    let cue = Cue {
        picture: false,
        start: ms(500),
        end: ms(1500),
        text: "Line".into(),
    };
    let range = |delay| {
        panel::loop_range(
            &cue,
            Timing::default().adjusted(Some(delay)),
            Some(ms(2000)),
        )
    };
    assert_eq!(range(-1500), None);
    assert_eq!(range(-1000), Some((ms(0), ms(500))));
    assert_eq!(range(1000), Some((ms(1500), ms(2000))));
    assert_eq!(range(1500), None);
    assert_eq!(
        panel::loop_range(&cue, Timing::default().adjusted(Some(2000)), None),
        Some((ms(2500), ms(3500)))
    );
}

#[test]
#[ignore = "run tools/test-tracks.sh"]
fn subtitle_navigation_real_files_watch_edits_while_paused() {
    let video = PathBuf::from(std::env::var_os("PLICO_TEST_TRACKS").unwrap());
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("翻译.srt");
    let write = |path: &std::path::Path, line: &str| {
        std::fs::write(
            path,
            format!("1\n00:00:01,000 --> 00:00:04,000\n{line}\n\n"),
        )
        .unwrap();
    };
    write(&file, "Original");
    let mut view = PlayerView::default();
    view.settings.watch_subtitles = true;
    let at = Duration::from_secs(2);
    view.open(video.with_file_name("silent.mkv"), Some((at, false)));
    let wait = |view: &mut PlayerView, ready: &dyn Fn(&Snapshot) -> bool| {
        let start = std::time::Instant::now();
        loop {
            view.poll_updates();
            let s = view.playback.as_ref().unwrap().snapshot();
            assert!(s.error.is_none(), "{:?}", s.error);
            if s.state == State::Paused && ready(&s) {
                assert_eq!(s.position, at);
                return s;
            }
            assert!(
                start.elapsed() < Duration::from_secs(6),
                "{:?} {:?}",
                s.primary.caption,
                s.secondary.caption
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    wait(&mut view, &|s| s.frame.is_some());
    view.apply(Action::Subtitle(Lane::Primary, Some(0)));
    view.playback
        .as_ref()
        .unwrap()
        .attach(Lane::Secondary, file.clone());
    let original = wait(&mut view, &|s| {
        s.secondary.caption.as_deref() == Some("Original")
    });
    let temp = dir.path().join("edit.tmp");
    write(&temp, "Atomic");
    std::fs::rename(&temp, &file).unwrap();
    let atomic = wait(&mut view, &|s| {
        s.secondary.caption.as_deref() == Some("Atomic")
    });
    assert_eq!(atomic.primary.revision, original.primary.revision);
    view.apply(Action::SwapSubtitles);
    wait(&mut view, &|s| {
        s.primary.revision == atomic.secondary.revision
    });
    write(&file, "Draft");
    write(&file, "Final");
    let edited = wait(&mut view, &|s| {
        s.primary.caption.as_deref() == Some("Final")
    });
    assert_eq!(edited.secondary.revision, original.primary.revision);
    view.apply(Action::Settings(settings::Settings {
        watch_subtitles: false,
        ..view.settings
    }));
    view.apply(Action::Delay(Lane::Primary, Some(100)));
    wait(&mut view, &|s| s.primary.timing.delay_ms == 100);
    write(&file, "Manual only");
    std::thread::sleep(Duration::from_millis(550));
    let paused = view.playback.as_ref().unwrap().snapshot();
    assert_eq!(paused.primary.revision, edited.primary.revision);
    view.apply(Action::Settings(settings::Settings {
        watch_subtitles: true,
        ..view.settings
    }));
    view.apply(Action::Delay(Lane::Primary, Some(100)));
    wait(&mut view, &|s| s.primary.timing.delay_ms == 200);
    write(&file, "Watching again");
    wait(&mut view, &|s| {
        s.primary.caption.as_deref() == Some("Watching again")
    });
    let worker = view.playback.take().unwrap().stop();
    let start = std::time::Instant::now();
    while !worker.is_finished() {
        assert!(
            start.elapsed() < Duration::from_secs(3),
            "file watcher kept the session alive"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    worker.join().unwrap();
}

#[test]
fn two_marks_update_jumps_loop_and_export_without_moving_the_playhead() {
    #[derive(Default)]
    struct Harness {
        state: Snapshot,
        panel: Transcript,
        action: Option<Action>,
    }
    impl TreeView for Harness {
        #[component]
        fn show(&mut self, ui: &mut Ui<'_>) {
            if let Some(action) = self.panel.panel(ui, &self.state, 272.) {
                if let Action::SyncSubtitle {
                    lane: Lane::Primary,
                    timing,
                    ..
                } = action
                {
                    self.state.primary.timing = timing;
                }
                self.action = Some(action);
            }
        }
    }
    let ms = Duration::from_millis;
    let mut h = Harness::default();
    h.state.seekable = true;
    h.state.primary.track = Some(0);
    h.state.position = ms(1550);
    let idx = &mut h.panel.indices[0];
    idx.scan = Scan::Ready;
    for (start, text) in [(1000, "Alpha"), (11_000, "Bravo")] {
        Arc::get_mut(&mut idx.cues).unwrap().push(Cue {
            start: ms(start),
            end: ms(start + 1000),
            text: text.into(),
            picture: false,
        });
    }
    idx.filter();
    let mut app = plico_tree::TreeTester::new(h);
    app.click("Fix drift");
    app.click("Cancel");
    assert!(app.view().action.is_none());
    app.click("Fix drift");
    app.click("Set A");
    assert!(app.view().action.is_none());
    app.view_mut().state.position = ms(12050);
    app.frame();
    app.focus_input("Search subtitles");
    app.type_text("Bravo");
    app.click("Set B");
    app.frame();
    assert_eq!(app.view().state.position, ms(12050));
    let timing = app.view().state.primary.timing;
    assert_eq!(timing.delay_ms, 500);
    assert_eq!(timing.percentage(), 105.);
    app.click("Bravo");
    assert!(matches!(app.view().action,Some(Action::Seek{position,..}) if position==ms(12050)));
    app.click("Loop subtitle");
    assert!(
        matches!(app.view().action,Some(Action::Tool(VideoTool::LoopRange(a,b))) if (a,b)==(ms(12050),ms(13100)))
    );
    app.click("SRT…");
    let Some(Action::SaveSubtitles(export)) = app.view_mut().action.take() else {
        panic!()
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("corrected.srt");
    export.save(&path).unwrap();
    let text = std::fs::read_to_string(path).unwrap();
    assert!(text.contains("00:00:01,550 --> 00:00:02,600"));
    assert!(text.contains("00:00:12,050 --> 00:00:13,100"));
    app.click("Reset");
    assert_eq!(app.view().state.primary.timing, Timing::default());
}

mod network;
