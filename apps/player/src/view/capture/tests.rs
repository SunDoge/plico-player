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
        &[("sidecar.mp4", "pgs"), ("external.mp4", "dvd")]
    } else {
        &[("styled.mp4", "ass"), ("plain.mp4", "text")]
    };
    for &(file, kind) in fixtures {
        if matches!(kind, "pgs" | "dvd") {
            view.settings.caption_style = tracks::Style {
                scale: 150,
                lift: 10,
                ..Default::default()
            }
            .into();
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
        match kind {
            "ass" => crate::view::tests::copy_dialogue(&mut view, Some("North\nSouth")),
            "pgs" | "dvd" => crate::view::tests::copy_dialogue(&mut view, None),
            _ => {}
        }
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
            let quick_dir = tempfile::tempdir().unwrap();
            view.set_screenshot_folder(Some(quick_dir.path().into()));
            assert!(view.on_unhandled_key(&key, Duration::ZERO));
            finish_export(&mut view);
            let quick = std::fs::read_dir(quick_dir.path())
                .unwrap()
                .next()
                .unwrap()
                .unwrap()
                .path();
            assert_eq!(
                quick
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .contains("-subtitles"),
                with_subtitles
            );
            if kind == "ass" && with_subtitles {
                verify_formats(&mut view, &key, &quick);
            }
            view.set_screenshot_folder(None);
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
            finish_export(&mut view);
            assert_eq!(std::fs::read(quick).unwrap(), std::fs::read(&path).unwrap());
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
                "pgs" | "dvd" => {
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
    fn wait(view: &mut PlayerView, ready: impl Fn(&Snapshot) -> bool) -> Snapshot {
        crate::view::tests::wait(view, &mut |s| {
            s.state == State::Paused && s.frame.is_some() && ready(s)
        });
        view.playback.as_ref().unwrap().snapshot()
    }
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
    view.apply(Action::CaptionStyle(yellow.into()));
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
    // Separate the two lanes while paused. A translated cue moves down
    // from the top and the primary pixels must remain byte-identical.
    let cyan = tracks::Style {
        ink: crate::subtitles::Ink::Cyan,
        scale: 75,
        lift: 10,
        backdrop: crate::subtitles::Backdrop::Heavy,
        ..Default::default()
    };
    view.apply(Action::CaptionStyle(tracks::Styles {
        primary: yellow,
        secondary: Some(cyan),
    }));
    let split = wait(&mut view, |s| {
        s.secondary.styled.as_ref().is_some_and(|layer| {
            layer.runs.iter().any(|run| {
                run.bitmap
                    .pixels()
                    .as_chunks::<4>()
                    .0
                    .contains(&[121, 234, 255, 255])
            })
        })
    });
    assert_eq!(split.position, both.position);
    let separate = crate::view::tests::copy_frame(&mut view, true);
    let (top, bottom) = separate.as_chunks::<4>().0.split_at(640 * 180);
    assert!(bottom == lower);
    let first = top
        .iter()
        .position(|p| p[0] < 155 && p[1] > 200 && p[2] > 220)
        .unwrap()
        / 640;
    assert!((56..90).contains(&first), "first cyan row {first}");
    // Resizing the selected translation while paused keeps the main cue still.
    view.transcript.select(Lane::Secondary);
    let resize = shortcuts::Command::SubtitleSize;
    let before_resize = split.secondary.styled.as_ref().unwrap();
    view.run_shortcut(resize(1), Duration::ZERO);
    let enlarged = wait(&mut view, |s| {
        s.secondary
            .styled
            .as_ref()
            .is_some_and(|layer| !std::sync::Arc::ptr_eq(layer, before_resize))
    });
    assert_eq!(enlarged.position, both.position);
    assert_eq!(view.settings.caption_style.secondary.unwrap().scale, 100);
    let pixels = crate::view::tests::copy_frame(&mut view, true);
    let (larger_top, unchanged_bottom) = pixels.as_chunks::<4>().0.split_at(640 * 180);
    assert!(larger_top != top && unchanged_bottom == bottom);
    view.run_shortcut(resize(-1), Duration::ZERO);
    let split = wait(&mut view, |s| {
        s.secondary.styled.as_ref().is_some_and(|layer| {
            !std::sync::Arc::ptr_eq(layer, enlarged.secondary.styled.as_ref().unwrap())
        })
    });
    assert!(crate::view::tests::copy_frame(&mut view, true) == separate);
    // Re-style an unchanged cue without a seek. The main lane must not move.
    let mono: crate::subtitles::Family = serde_json::from_str(r#""DejaVu Sans Mono""#).unwrap();
    if mono.name().is_some() {
        let before = split.secondary.styled.as_ref().unwrap();
        view.apply(Action::CaptionStyle(tracks::Styles {
            primary: yellow,
            secondary: Some(tracks::Style {
                family: mono,
                ..cyan
            }),
        }));
        crate::view::tests::wait(&mut view, &mut |s| {
            s.secondary
                .styled
                .as_ref()
                .is_some_and(|layer| !std::sync::Arc::ptr_eq(layer, before))
        });
        let after = crate::view::tests::copy_frame(&mut view, true);
        let (new_top, new_bottom) = after.as_chunks::<4>().0.split_at(640 * 180);
        assert!(new_top != top);
        assert!(new_bottom == bottom);
        assert_eq!(
            view.playback.as_ref().unwrap().snapshot().position,
            both.position
        );
        view.apply(Action::CaptionStyle(tracks::Styles {
            primary: yellow,
            secondary: Some(cyan),
        }));
    }
    view.apply(Action::SwapSubtitles);
    wait(&mut view, |s| {
        s.primary.caption.as_deref() == Some("Translation")
    });
    let swapped = crate::view::tests::copy_frame(&mut view, true);
    let (upper, lower) = swapped.as_chunks::<4>().0.split_at(640 * 180);
    assert!(upper.iter().any(|p| p[0] < 155 && p[1] > 200 && p[2] > 220));
    assert!(lower.iter().any(|p| p[0] > 230 && p[1] > 190 && p[2] < 110));
    view.apply(Action::SwapSubtitles);
    wait(&mut view, |s| {
        s.secondary.caption.as_deref() == Some("Translation")
    });
    view.apply(Action::CaptionStyle(yellow.into()));
    wait(&mut view, |s| {
        s.secondary.styled.as_ref().is_some_and(|layer| {
            layer.runs.iter().any(|run| {
                run.bitmap
                    .pixels()
                    .as_chunks::<4>()
                    .0
                    .contains(&[255, 223, 88, 255])
            })
        })
    });
    view.apply(Action::Delay(Lane::Secondary, Some(1500)));
    wait(&mut view, |s| {
        s.secondary.timing.delay_ms == 1500
            && s.secondary.caption.is_none()
            && s.primary.caption.is_some()
            && s.primary.timing.delay_ms == 0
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
    // When only the linked secondary track is enabled, adjust the shared
    // preference without silently creating a separate style.
    for (step, expected) in [
        (-1, 75),
        (-1, 75),
        (1, 100),
        (1, 125),
        (1, 150),
        (1, 200),
        (1, 200),
        (0, 100),
    ] {
        view.run_shortcut(resize(step), Duration::ZERO);
        let styles = view.settings.caption_style;
        assert!(styles.secondary.is_none());
        assert_eq!(styles.primary.scale, expected);
        assert_eq!(styles.for_lane(Lane::Secondary).scale, expected);
    }
    view.apply(Action::Subtitle(Lane::Secondary, None));
    wait(&mut view, |s| {
        !s.has_subtitles() && s.secondary.caption.is_none()
    });
    assert!(!view.run_shortcut(resize(1), Duration::ZERO));
    assert_eq!(view.settings.caption_style.primary.scale, 100);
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
        Format::Png.save(&exported, Path::new(&path)).unwrap();
    }
}

#[test]
fn original_subtitle_export_is_pinned_and_preserves_styling_and_encoding() {
    let dir = tempfile::tempdir().unwrap();
    let mut view = PlayerView::default();
    view.path = Some("Episode.01.mp4".into());
    let source = tempfile::Builder::new()
        .suffix(".ass")
        .tempfile()
        .unwrap()
        .into_temp_path();
    let temp = source.to_path_buf();
    let data = b"[Script Info]\r\nTitle: \x82\xa0\r\n[Events]\r\nDialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,{\\i1}Hello\r\n";
    std::fs::write(&source, data).unwrap();
    view.apply(Action::SaveOriginal(std::sync::Arc::new(source)));
    let request = view.take_effect().unwrap();
    let EffectPayload::DialogSave(dialog) = &request.payload else {
        panic!()
    };
    assert_eq!(dialog.default_name.as_deref(), Some("Episode.01.ass"));
    view.path = Some("Another movie.mkv".into());
    assert!(temp.exists());
    let dest = dir.path().join("Original");
    view.complete_effect(EffectCompletion {
        id: request.id,
        op: request.payload.op(),
        result: EffectResult::DialogPaths(Some(vec![dest.to_string_lossy().into_owned()])),
    });
    drop(view);
    assert!(!temp.exists());
    let saved = dest.with_extension("ass");
    assert_eq!(std::fs::read(&saved).unwrap(), data);
    assert!(write_subtitle(&saved, "ass", |_| Ok(())).is_err());
    assert_eq!(std::fs::read(&saved).unwrap(), data);
    assert!(write_subtitle(&saved.with_extension("srt"), "ass", |_| Ok(())).is_err());
}

#[test]
fn screenshot_folder_is_optional_and_independent_of_playlist() {
    use plico_platform::{app_dirs::AppDirectories, preferences::Preferences};
    let dir = tempfile::tempdir().unwrap();
    let open = || {
        PlayerView::default().with_store(Preferences::new(&AppDirectories::isolated(
            dir.path(),
            dir.path(),
        )))
    };
    let mut view = open();
    assert!(view.capture.folder.is_none());
    view.apply(Action::Choose(Picker::ScreenshotFolder));
    let request = view.take_effect().unwrap();
    assert!(matches!(
        request.payload,
        EffectPayload::DialogPickDirectory(_)
    ));
    view.complete_effect(EffectCompletion {
        id: request.id,
        op: request.payload.op(),
        result: EffectResult::DialogPaths(Some(vec![dir.path().display().to_string()])),
    });
    assert!(view.list.files.is_empty());
    drop(view);
    let mut view = open();
    assert_eq!(view.capture.folder.as_deref(), Some(dir.path()));
    view.apply(Action::ClearScreenshotFolder);
    drop(view);
    assert!(open().capture.folder.is_none());
}

#[test]
fn repeated_screenshots_never_replace_existing_files() {
    let dir = tempfile::tempdir().unwrap();
    let image = Bitmap::from_rgba(1, 1, vec![128, 32, 0, 255]).unwrap();
    let stem = quick_name(".テスト", "-0ms");
    assert_eq!(stem, "テスト-0ms");
    let first = dir.path().join("テスト-0ms.png");
    std::fs::write(&first, b"original").unwrap();
    for n in 2..=3 {
        let file = Format::Png.quick_save(&image, dir.path(), &stem).unwrap();
        assert_eq!(file, format!("テスト-0ms-{n}.png"));
        assert!(dir.path().join(file).is_file());
    }
    assert_eq!(std::fs::read(first).unwrap(), b"original");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 3);
}

#[test]
#[ignore = "tools/test-video.sh"]
fn video_tools_quick_screenshot_retries_the_original_frame() {
    let dir = tempfile::tempdir().unwrap();
    let mut view = PlayerView::default();
    let paused = Some((Duration::ZERO, false));
    view.open(std::env::var_os("PLICO_TEST_VIDEO").unwrap().into(), paused);
    crate::view::tests::wait(&mut view, &mut |s| {
        s.state == State::Paused && s.frame.is_some()
    });
    let key = KeyEvent::logical(plico::KeyPhase::Down, "c", Modifiers::empty());
    view.set_screenshot_folder(Some(dir.path().into()));
    for _ in 0..4 {
        assert!(view.on_unhandled_key(&key, Duration::ZERO));
    }
    assert_eq!(view.capture.saving.len(), 3);
    assert_eq!(view.capture.message.as_deref(), Some("Export in progress"));
    finish_export(&mut view);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 3);
    assert!(view.take_effect().is_none());
    let first = std::fs::read_dir(dir.path())
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let original = std::fs::read(first).unwrap();
    view.set_screenshot_folder(Some(dir.path().join("removed")));
    assert!(view.on_unhandled_key(&key, Duration::ZERO));
    finish_export(&mut view);
    let request = view.take_effect().unwrap();
    assert!(matches!(request.payload, EffectPayload::DialogSave(_)));
    view.open(std::env::var_os("PLICO_TEST_PAL").unwrap().into(), paused);
    crate::view::tests::wait(&mut view, &mut |s| {
        s.state == State::Paused && s.frame.is_some()
    });
    let retry = dir.path().join("retry.png");
    view.complete_effect(EffectCompletion {
        id: request.id,
        op: request.payload.op(),
        result: EffectResult::DialogPaths(Some(vec![retry.display().to_string()])),
    });
    finish_export(&mut view);
    assert_eq!(std::fs::read(retry).unwrap(), original);
    view.apply(Action::Capture);
    assert!(matches!(
        view.take_effect().unwrap().payload,
        EffectPayload::DialogSave(_)
    ));
}

fn finish_export(view: &mut PlayerView) {
    let start = std::time::Instant::now();
    while !view.capture.saving.is_empty() {
        view.poll_capture();
        assert!(start.elapsed() < Duration::from_secs(6));
        std::thread::sleep(Duration::from_millis(4));
    }
    assert!(view.load_error.is_none(), "{:?}", view.load_error);
}

// Reuse the same paused frame with two colored ASS overlays. The worker
// must retain the selected format even if settings change before it runs.
fn verify_formats(view: &mut PlayerView, key: &KeyEvent, png: &Path) {
    let expected = ::image::open(png).unwrap().into_rgba8();
    for (format, kind) in [
        (Format::Jpeg, ::image::ImageFormat::Jpeg),
        (Format::Webp, ::image::ImageFormat::WebP),
    ] {
        view.settings.screenshot_format = format;
        assert!(view.on_unhandled_key(key, Duration::ZERO));
        view.settings.screenshot_format = Format::Png;
        finish_export(view);
        let bytes = std::fs::read(png.with_extension(format.extension())).unwrap();
        assert_eq!(::image::guess_format(&bytes).unwrap(), kind);
        let actual = ::image::load_from_memory(&bytes).unwrap().into_rgba8();
        assert_eq!(actual.dimensions(), expected.dimensions());
        if format == Format::Webp {
            assert!(expected == actual);
        } else {
            let (top, bottom) = actual.as_raw().as_chunks::<4>().0.split_at(640 * 180);
            assert!(top.iter().any(|p| p[0] > 200 && p[1] > 200 && p[2] < 70));
            assert!(bottom.iter().any(|p| p[0] < 70 && p[1] > 200 && p[2] > 200));
        }
    }
}

#[test]
fn screenshot_format_survives_retry_and_explicit_extensions_win() {
    let dir = tempfile::tempdir().unwrap();
    let mut view = PlayerView::default();
    let bitmap = Bitmap::from_rgba(13, 7, [12, 87, 185, 255].repeat(91)).unwrap();
    for (name, expected) in [("bare", "bare.webp"), ("manual.JPEG", "manual.JPEG")] {
        let image = bitmap.clone();
        view.start_export(Box::new(move || {
            Ok(Output::Retry(image, "frame".into(), Format::Webp))
        }));
        finish_export(&mut view);
        let request = view.take_effect().unwrap();
        let EffectPayload::DialogSave(dialog) = &request.payload else {
            panic!()
        };
        assert_eq!(dialog.default_name.as_deref(), Some("frame.webp"));
        assert_eq!(dialog.filters[0].extensions[0], "webp");
        view.complete_effect(EffectCompletion {
            id: request.id,
            op: request.payload.op(),
            result: EffectResult::DialogPaths(Some(vec![
                dir.path().join(name).display().to_string(),
            ])),
        });
        finish_export(&mut view);
        let file = dir.path().join(expected);
        let decoded = ::image::open(file).unwrap().into_rgba8();
        assert_eq!(decoded.dimensions(), (13, 7));
        assert!(
            decoded
                .as_raw()
                .iter()
                .zip(bitmap.pixels())
                .all(|(a, b)| a.abs_diff(*b) <= 3)
        );
    }
    assert!(
        Format::Webp
            .save(&bitmap, &dir.path().join("bare"))
            .is_err()
    );
    assert!(
        Format::Jpeg
            .save(&bitmap, &dir.path().join("bad.txt"))
            .is_err()
    );
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
}
