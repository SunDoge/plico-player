use super::*;

#[test]
#[ignore = "tools/test-ass.sh or tools/test-pgs.sh supplies the video and subtitles"]
fn export_visible_subtitles() {
    let root = PathBuf::from(std::env::var_os("PLICO_TEST_EXPORT").unwrap());
    let mut view = PlayerView::default();
    #[cfg(target_os = "linux")]
    let hardware = std::env::var_os("PLICO_TEST_GPU").is_some();
    #[cfg(target_os = "linux")]
    if hardware {
        view.gpu = Some(crate::gpu::tests::renderer().external_gpu_context());
        view.wake = Some(std::sync::Arc::new(|| {}));
    }
    let fixtures: &[(&str, &str)] = if root.join("sidecar.mp4").exists() {
        &[("sidecar.mp4", "pgs")]
    } else {
        &[("styled.mp4", "ass"), ("plain.mp4", "text")]
    };
    for &(file, kind) in fixtures {
        if kind == "pgs" {
            view.settings.caption_style = tracks::Style {
                scale: 150,
                lift: 10,
                ..Default::default()
            };
        }
        view.open(root.join(file), Some((Duration::from_secs(2), false)));
        let wait = |view: &mut PlayerView, ready: fn(&Snapshot) -> bool| {
            let start = std::time::Instant::now();
            loop {
                view.poll_updates();
                let s = view.playback.as_ref().unwrap().snapshot();
                assert_ne!(s.state, State::Failed, "{:?}", s.error);
                if s.state == State::Paused && s.frame.is_some() && ready(&s) {
                    #[cfg(target_os = "linux")]
                    assert_eq!(matches!(s.frame, Some(Picture::External(_))), hardware);
                    break;
                }
                assert!(
                    start.elapsed() < Duration::from_secs(8),
                    "{file}: {:?}",
                    s.error
                );
                std::thread::sleep(Duration::from_millis(3));
            }
        };
        wait(&mut view, |s| {
            s.primary.styled.is_some() || s.primary.caption.is_some()
        });
        let _mini = view.pip_factory(std::sync::Arc::new(plico::SystemClock::default()))(
            plico_desktop::initial_window_resource_key(1),
            &plico_desktop::WindowOptions::new(),
        )
        .unwrap();
        view.sync_pip();
        assert!(view.pip.has_primary_overlay());
        for (requested, hidden) in [(false, false), (true, true), (true, false)] {
            if requested {
                let key = KeyEvent::logical(plico::KeyPhase::Down, "s", Modifiers::SHIFT);
                assert!(view.on_unhandled_key(&key, Duration::ZERO));
                view.poll_updates();
                assert_eq!(view.pip.has_primary_overlay(), !hidden);
                let state = view.visible_snapshot().unwrap();
                assert!(state.primary.track.is_some());
                assert_eq!(
                    state.primary.caption.is_none() && state.primary.styled.is_none(),
                    hidden
                );
            }
            let with_subtitles = requested && !hidden;
            let modifiers = if requested {
                Modifiers::SHIFT
            } else {
                Modifiers::empty()
            };
            let key = KeyEvent::logical(plico::KeyPhase::Down, "c", modifiers);
            assert!(view.on_unhandled_key(&key, Duration::ZERO));
            let request = view.take_effect().unwrap();
            let EffectPayload::DialogSave(dialog) = &request.payload else {
                panic!()
            };
            assert_eq!(
                dialog.default_name.as_ref().unwrap().contains("-subtitles"),
                with_subtitles
            );
            if with_subtitles {
                // Closing the track after pressing the shortcut must not change the PNG.
                view.apply(Action::Subtitle(crate::subtitles::Lane::Primary, None));
                wait(&mut view, |s| s.primary.track.is_none());
            }
            let path = root.join(format!("{kind}-{with_subtitles}-{hidden}.png"));
            view.complete_effect(EffectCompletion {
                id: request.id,
                op: request.payload.op(),
                result: EffectResult::DialogPaths(Some(vec![path.to_string_lossy().into_owned()])),
            });
            let start = std::time::Instant::now();
            while view.capture.saving.is_some() {
                view.poll_updates();
                assert!(start.elapsed() < Duration::from_secs(5));
                std::thread::sleep(Duration::from_millis(4));
            }
            assert!(view.load_error.is_none(), "{:?}", view.load_error);
            let mut png =
                png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).unwrap()))
                    .read_info()
                    .unwrap();
            let mut data = vec![0; png.output_buffer_size().unwrap()];
            let info = png.next_frame(&mut data).unwrap();
            assert_eq!([info.width, info.height], [640, 360]);
            let pixels = data.as_chunks::<4>().0;
            let (top, bottom) = pixels.split_at(640 * 180);
            if !with_subtitles {
                assert!(pixels.iter().all(|p| p[0] < 100 && p[1] < 100));
                continue;
            }
            let white = |p: &[u8; 4]| p[..3].iter().all(|c| *c > 220);
            match kind {
                "ass" => {
                    assert!(top.iter().any(|p| p[0] > 220 && p[1] > 220 && p[2] < 30));
                    assert!(bottom.iter().any(|p| p[0] < 30 && p[1] > 220 && p[2] > 220));
                }
                "pgs" => {
                    assert!(pixels[210 * 640..274 * 640].iter().any(white));
                    assert!(!pixels[275 * 640..].iter().any(white));
                    assert!(
                        pixels
                            .iter()
                            .any(|p| (120..170).contains(&p[0]) && p[1] < 50 && p[3] == 255)
                    );
                }
                "text" => {
                    assert!(!top.iter().any(white));
                    assert!(bottom.iter().filter(|p| white(p)).count() > 60);
                }
                _ => unreachable!(),
            }
        }
    }
}

#[test]
#[ignore = "tools/test-ass.sh supplies embedded and external subtitle tracks"]
fn dual_subtitles() {
    let root = PathBuf::from(std::env::var_os("PLICO_TEST_ASS").unwrap());
    let mut view = PlayerView::default();
    view.open(root.join("dual.mkv"), Some((Duration::from_secs(2), false)));
    let wait = |view: &mut PlayerView, ready: fn(&Snapshot) -> bool| {
        let start = std::time::Instant::now();
        loop {
            view.poll_updates();
            let s = view.playback.as_ref().unwrap().snapshot();
            if s.state == State::Paused && s.frame.is_some() && ready(&s) {
                return s;
            }
            assert!(
                start.elapsed() < Duration::from_secs(6),
                "at {:?} primary {:?}, secondary {:?}, error {:?}",
                s.position,
                s.primary.caption,
                s.secondary.caption,
                s.error
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    wait(&mut view, |_| true);
    view.apply(Action::Subtitle(Lane::Primary, Some(0)));
    let initial = wait(&mut view, |s| s.primary.caption.is_some());
    view.choose_file(Picker::Subtitle(Lane::Secondary));
    let request = view.take_effect().unwrap();
    view.complete_effect(EffectCompletion {
        id: request.id,
        op: request.payload.op(),
        result: EffectResult::DialogPaths(Some(vec![
            root.join("translation.srt").to_string_lossy().into_owned(),
        ])),
    });
    let both = wait(&mut view, |s| {
        s.secondary.caption.as_deref() == Some("Translation")
    });
    assert_eq!(both.primary.revision, initial.primary.revision);
    assert_eq!(both.primary.caption, initial.primary.caption);
    let style = tracks::Style::default();
    let layers = [
        composite::Caption::snapshot(&both.primary, style, Lane::Primary),
        composite::Caption::snapshot(&both.secondary, style, Lane::Secondary),
    ];
    // A paused frame must refresh both lanes, without mutating the pending capture.
    let yellow = tracks::Style {
        ink: crate::subtitles::Ink::Yellow,
        backdrop: crate::subtitles::Backdrop::Outline,
        ..style
    };
    view.apply(Action::CaptionStyle(yellow));
    let changed = wait(&mut view, |s| {
        [&s.primary, &s.secondary].iter().all(|track| {
            track.styled.as_ref().is_some_and(|layer| {
                layer.runs.iter().any(|run| {
                    run.bitmap
                        .pixels()
                        .as_chunks::<4>()
                        .0
                        .contains(&[255, 223, 88, 255])
                })
            })
        })
    });
    let Some(Picture::Bitmap(image)) = changed.frame else {
        panic!()
    };
    let colored = composite::Caption::composite(
        [
            composite::Caption::snapshot(&changed.primary, yellow, Lane::Primary),
            composite::Caption::snapshot(&changed.secondary, yellow, Lane::Secondary),
        ],
        image,
    )
    .unwrap();
    let (upper, lower) = colored.pixels().as_chunks::<4>().0.split_at(640 * 180);
    for half in [upper, lower] {
        assert!(half.iter().any(|p| p[0] > 230 && p[1] > 190 && p[2] < 110));
    }
    view.apply(Action::Delay(Lane::Secondary, Some(1500)));
    wait(&mut view, |s| {
        s.secondary.delay_ms == 1500
            && s.secondary.caption.is_none()
            && s.primary.caption.is_some()
            && s.primary.delay_ms == 0
    });
    view.playback.as_ref().unwrap().seek(Duration::from_secs(5));
    wait(&mut view, |s| {
        s.position == Duration::from_secs(5)
            && s.secondary.caption.as_deref() == Some("Translation")
            && s.primary.caption.is_none()
    });
    view.playback.as_ref().unwrap().seek(Duration::from_secs(2));
    wait(&mut view, |s| {
        s.position == Duration::from_secs(2)
            && s.secondary.caption.is_none()
            && s.primary.caption.is_some()
    });
    view.apply(Action::Delay(Lane::Secondary, None));
    wait(&mut view, |s| s.secondary.caption.is_some());
    view.apply(Action::Subtitle(Lane::Primary, None));
    wait(&mut view, |s| {
        s.primary.track.is_none() && s.secondary.caption.is_some() && s.has_subtitles()
    });
    view.apply(Action::Subtitle(Lane::Secondary, None));
    wait(&mut view, |s| {
        !s.has_subtitles() && s.secondary.caption.is_none()
    });
    let Some(Picture::Bitmap(image)) = both.frame else {
        panic!()
    };
    let exported = composite::Caption::composite(layers, image).unwrap();
    let (top, bottom) = exported.pixels().as_chunks::<4>().0.split_at(640 * 180);
    for half in [top, bottom] {
        assert!(
            half.iter()
                .filter(|p| p[..3].iter().all(|v| *v > 220))
                .count()
                > 60
        );
    }
    if let Some(path) = std::env::var_os("PLICO_TEST_DUAL_PNG") {
        save(&exported, Path::new(&path)).unwrap();
    }
}
