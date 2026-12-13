use super::*;

#[test]
fn cancelling_the_chooser_rebuilds_and_allows_another_request() {
    let mut view = PlayerView::default();
    view.choose_file(Picker::Open);
    let request = view.take_effect().unwrap();

    view.choose_file(Picker::Open);
    assert!(view.take_effect().is_none());

    view.complete_effect(EffectCompletion {
        id: request.id,
        op: request.payload.op(),
        result: EffectResult::DialogPaths(None),
    });

    assert!(view.poll_updates());
    assert!(view.playback.is_none());
    view.choose_file(Picker::Open);
    assert_ne!(view.take_effect().unwrap().id, request.id);
}

#[test]
fn dropping_multiple_files_preserves_order_and_excludes_remote_urls() {
    let data = DropData::Uris(
        vec![
            "file:///tmp/a%20b.mp4".into(),
            "https://example.org/ignored.mp4".into(),
            "file:///tmp/second.mkv".into(),
        ]
        .into(),
    );
    let files: Vec<_> = local_paths(&data).collect();
    assert_eq!(
        files,
        [
            PathBuf::from("/tmp/a b.mp4"),
            PathBuf::from("/tmp/second.mkv")
        ]
    );
}

#[test]
fn adding_files_keeps_current_selection_and_gain() {
    let mut view = PlayerView::with_files(vec!["a".into(), "b".into()]);
    view.list.current = 1;
    view.apply(Action::Volume(60));
    view.apply(Action::Mute);
    assert_eq!(view.settings.volume.gain(), 0.);
    view.apply(Action::Choose(Picker::Append));
    let request = view.take_effect().unwrap();
    assert!(matches!(&request.payload, EffectPayload::DialogOpen(dialog) if dialog.multiple));
    view.complete_effect(EffectCompletion {
        id: request.id,
        op: request.payload.op(),
        result: EffectResult::DialogPaths(Some(vec!["c".into(), "d".into()])),
    });
    assert_eq!(view.list.files.len(), 4);
    assert_eq!(view.list.current, 1);
    assert_eq!(view.list.files[2], PathBuf::from("c"));
    view.apply(Action::Mute);
    assert_eq!(view.settings.volume.gain(), 0.6);
}

#[test]
#[ignore = "requires a short video at PLICO_TEST_VIDEO and libplacebo Vulkan"]
fn playlist_advances_once_and_stops_at_end() {
    let file = PathBuf::from(std::env::var_os("PLICO_TEST_VIDEO").unwrap());
    let mut view = PlayerView::with_files(vec![file.clone(), file]);
    view.set_gpu_context(None);
    let start = std::time::Instant::now();
    let mut first = false;
    let mut second = false;
    loop {
        view.poll_updates();
        let state = view.playback.as_ref().unwrap().snapshot();
        assert_ne!(state.state, State::Failed, "{:?}", state.error);
        if state.frame.is_some() {
            if view.list.current == 0 {
                assert!(!second);
                first = true;
            } else {
                second = true;
            }
        }
        if state.state == State::Ended && view.list.current == 1 {
            assert!(first && second);
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(10));
    }
}

pub(super) fn wait(view: &mut PlayerView, ready: &mut dyn FnMut(&Snapshot) -> bool) {
    let start = std::time::Instant::now();
    loop {
        view.poll_updates();
        let s = view.playback.as_ref().unwrap().snapshot();
        assert_ne!(s.state, State::Failed, "{:?}", s.error);
        if ready(&s) {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "{:?} {:?} {:?}",
            s.state,
            s.position,
            s.region
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

pub(super) fn copy_dialogue(view: &mut PlayerView, expected: Option<&str>) {
    assert!(view.run_shortcut(shortcuts::Command::CopySubtitle, Duration::ZERO));
    let Some(expected) = expected else {
        assert!(view.take_effect().is_none());
        return;
    };
    let request = view.take_effect().expect("subtitle clipboard request");
    let EffectPayload::ClipboardWrite { text } = &request.payload else {
        panic!("expected plain text")
    };
    assert_eq!(text, expected);
    view.complete_effect(EffectCompletion {
        id: request.id,
        op: request.payload.op(),
        result: EffectResult::Unit,
    });
}

pub(super) fn copy_frame(view: &mut PlayerView, subtitles: bool) -> Vec<u8> {
    let modifiers = if subtitles {
        Modifiers::SHIFT
    } else {
        Modifiers::empty()
    };
    assert!(view.shortcut(
        &KeyEvent::logical(plico::KeyPhase::Down, "y", modifiers),
        Duration::ZERO
    ));
    let start = std::time::Instant::now();
    loop {
        view.poll_capture();
        if let Some(req) = view.take_effect() {
            let EffectPayload::ClipboardWriteContent(content) = &req.payload else {
                panic!("expected clipboard effect")
            };
            view.complete_effect(EffectCompletion {
                id: req.id,
                op: req.payload.op(),
                result: EffectResult::Unit,
            });
            let image = content.image.as_ref().unwrap();
            assert_eq!(image.rgba.len(), (image.width * image.height * 4) as usize);
            return image.rgba.clone();
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "{:?}",
            view.load_error
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn capture_png(view: &mut PlayerView, size: (u32, u32)) -> Vec<u8> {
    view.apply(Action::Capture);
    let request = view.take_effect().unwrap();
    assert!(matches!(request.payload, EffectPayload::DialogSave(_)));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("capture.png");
    view.complete_effect(EffectCompletion {
        id: request.id,
        op: request.payload.op(),
        result: EffectResult::DialogPaths(Some(vec![path.to_string_lossy().into_owned()])),
    });
    wait(view, &mut |_| path.exists());
    let mut png = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).unwrap()))
        .read_info()
        .unwrap();
    assert_eq!(png.info().size(), size);
    let mut rgba = vec![0; png.output_buffer_size().unwrap()];
    png.next_frame(&mut rgba).unwrap();
    rgba
}

#[test]
#[ignore = "tools/test-video.sh supplies a rotated split-color video"]
fn zoom_png_matches_paused_viewport() {
    use crate::playback::{Aspect, VideoSettings};
    let mut view = PlayerView::default();
    let path = PathBuf::from(std::env::var_os("PLICO_TEST_PORTRAIT").unwrap());
    view.open(path, Some((Duration::ZERO, false)));
    wait(&mut view, &mut |s| {
        s.state == State::Paused && s.frame.is_some()
    });
    let position = view.playback.as_ref().unwrap().snapshot().position;
    view.apply(Action::Tool(VideoTool::VideoSettings(VideoSettings {
        crop: Aspect::Square,
        ..Default::default()
    })));
    let shortcut = |view: &mut PlayerView, key: &'static str| {
        let modifiers = if cfg!(target_os = "macos") {
            Modifiers::META
        } else {
            Modifiers::CONTROL
        };
        assert!(view.on_unhandled_key(
            &KeyEvent::logical(plico::KeyPhase::Down, key, modifiers),
            Duration::ZERO
        ));
    };
    for _ in 0..10 {
        shortcut(&mut view, "=");
    }
    view.apply(Action::Navigate(Navigation {
        drag: [0., 0.5],
        ..Default::default()
    }));
    wait(&mut view, &mut |s| {
        s.geometry.zoom.percent() == 200 && s.geometry.zoom.center() == [0., -0.25]
    });
    let zoomed = capture_png(&mut view, (360, 360));
    shortcut(&mut view, "0");
    wait(&mut view, &mut |s| s.geometry.zoom == Default::default());
    let fit = capture_png(&mut view, (360, 360));
    // The lower part of the frame changes from green back to red at Fit.
    let sample = (320 * 360 + 180) * 4;
    assert!(zoomed[sample + 1] > 200 && zoomed[sample] < 40);
    assert!(fit[sample] > 200 && fit[sample + 1] < 40);
    // A pinch anchored at the top edge produces the same crop as the
    // keyboard zoom followed by a half-height drag.
    view.apply(Action::Navigate(Navigation {
        target: Some(200),
        anchor: [0., -0.5],
        ..Default::default()
    }));
    wait(&mut view, &mut |s| s.geometry.zoom.percent() == 200);
    assert_eq!(capture_png(&mut view, (360, 360)), zoomed);
    let end = view.playback.as_ref().unwrap().snapshot();
    assert_eq!(end.state, State::Paused);
    assert_eq!(end.position, position);
}

#[test]
#[ignore = "requires PLICO_TEST_VIDEO with the alternating one-second fixture"]
fn video_tools_loop_and_save_paused_frame() {
    use crate::playback::{Loop, VideoSettings};
    let file = PathBuf::from(std::env::var_os("PLICO_TEST_VIDEO").unwrap());
    let mut view = PlayerView::with_files(vec![file]);
    view.set_gpu_context(None);
    wait(&mut view, &mut |s| s.frame.is_some());
    view.apply(Action::Toggle);
    wait(&mut view, &mut |s| s.state == State::Paused);
    for digit in [5, 9, 1] {
        let event = KeyEvent::logical(plico::KeyPhase::Down, digit.to_string(), Modifiers::empty());
        assert!(view.shortcut(&event, Duration::ZERO));
        wait(&mut view, &mut |s| {
            s.state == State::Paused && s.position == Duration::from_millis(digit * 100)
        });
    }
    view.apply(Action::Tool(VideoTool::VideoSettings(VideoSettings {
        turns: 1,
        ..Default::default()
    })));
    wait(
        &mut view,
        &mut |s| matches!(&s.frame,Some(Picture::Bitmap(image)) if image.dimensions()==[720,1280]),
    );
    let paused = view.playback.as_ref().unwrap().snapshot();
    let mut settings = paused.geometry;
    settings.crop = crate::playback::Aspect::Classic;
    settings.color.saturation = -100;
    view.apply(Action::Tool(VideoTool::VideoSettings(settings)));
    wait(&mut view, &mut |s| {
        s.geometry == settings
            && matches!(&s.frame, Some(Picture::Bitmap(image))
            if image.dimensions() == [720, 960] && image.pixels()[0].abs_diff(image.pixels()[1]) < 5)
    });
    assert_eq!(
        view.playback.as_ref().unwrap().snapshot().position,
        paused.position
    );
    let copied = copy_frame(&mut view, false);
    let rgba = capture_png(&mut view, (720, 960));
    assert!(copied == rgba);
    let mid = (480 * 720 + 360) * 4;
    let rgb = &rgba[mid..mid + 3];
    assert!(rgb[0] > 25 && rgb[0].abs_diff(rgb[1]) < 5 && rgb[1].abs_diff(rgb[2]) < 5);
    let a = Duration::from_millis(100);
    let b = Duration::from_millis(500);
    for position in [a, b] {
        view.apply(Action::Seek {
            position,
            now: Duration::ZERO,
        });
        wait(&mut view, &mut |s| s.position == position);
        view.apply(Action::Tool(VideoTool::Mark));
    }
    wait(&mut view, &mut |s| {
        s.region == Loop::Range(a, b) && s.position == a
    });
    view.apply(Action::Toggle);
    for _ in 0..2 {
        wait(&mut view, &mut |s| s.position > Duration::from_millis(300));
        wait(&mut view, &mut |s| {
            s.position < Duration::from_millis(200) && s.position >= a
        });
    }
    view.apply(Action::Tool(VideoTool::Mark));
    wait(&mut view, &mut |s| {
        s.region == Loop::Off && s.state == State::Ended
    });
}

#[test]
#[ignore = "tools/test-music.sh supplies a private audio sink"]
fn music_pause_on_open_loads_cover_without_advancing_audio() {
    let dir = PathBuf::from(std::env::var_os("PLICO_TEST_MUSIC").unwrap());
    let mut view = PlayerView::default();
    view.settings.pause_on_open = true;
    view.apply(Action::Open(vec![dir.join("song.mp3")]));
    wait(&mut view, &mut |s| {
        s.music() && s.audio.is_some() && s.tracks.cover.is_some()
    });
    std::thread::sleep(Duration::from_millis(150));
    let snapshot = view.playback.as_ref().unwrap().snapshot();
    assert_eq!(snapshot.state, State::Paused);
    assert!(!snapshot.wants_playback);
    assert!(snapshot.position.is_zero());
    view.apply(Action::SetPlaying(true));
    wait(&mut view, &mut |s| {
        s.state == State::Playing && s.position >= Duration::from_millis(100)
    });
}

#[test]
#[ignore = "run tools/test-music.sh with a working audio output"]
fn music_mixed_queue() {
    let root = PathBuf::from(std::env::var_os("PLICO_TEST_MUSIC").unwrap());
    let mut view = PlayerView::with_files(vec![
        root.join("song.mp3"),
        root.join("clip.mp4"),
        root.join("plain.flac"),
    ]);
    view.set_gpu_context(None);
    let wait = |view: &mut PlayerView, index: usize, ready: &dyn Fn(&Snapshot) -> bool| {
        let start = std::time::Instant::now();
        loop {
            view.poll_updates();
            let s = view.playback.as_ref().unwrap().snapshot();
            assert_ne!(s.state, State::Failed, "{:?}", s.error);
            assert!(view.list.current <= index);
            if view.list.current == index && ready(&s) {
                return s;
            }
            assert!(
                start.elapsed() < Duration::from_secs(8),
                "want {index}, got {} {:?} {:?}",
                view.list.current,
                s.state,
                s.position
            );
            std::thread::sleep(Duration::from_millis(8));
        }
    };
    let song = wait(&mut view, 0, &|s| s.position >= Duration::from_millis(150));
    assert!(song.music() && song.seekable && song.frame.is_none());
    assert_eq!(song.primary.caption.as_deref(), Some("First line"));
    assert_eq!(song.tracks.title.as_deref(), Some("Late summer"));
    assert_eq!(song.tracks.artist.as_deref(), Some("Plico"));
    assert_eq!(song.tracks.album.as_deref(), Some("Field recordings"));
    assert_eq!(song.tracks.cover.as_ref().unwrap().dimensions(), [300, 300]);
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        let bytes = song.tracks.artwork.as_deref().unwrap();
        let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
            .read_info()
            .unwrap();
        let mut rgba = vec![0; reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut rgba).unwrap();
        assert_eq!(rgba, song.tracks.cover.as_ref().unwrap().pixels());
    }
    view.apply(Action::Toggle);
    wait(&mut view, 0, &|s| s.state == State::Paused);
    let paused = view.playback.as_ref().unwrap().snapshot().position;
    let original = view.list.files.clone();
    view.apply(Action::Arrange(playlist::Arrange::Reverse));
    assert_eq!(view.list.current, 2);
    view.apply(Action::Arrange(playlist::Arrange::Name));
    assert_eq!(view.list.files[view.list.current], root.join("song.mp3"));
    view.apply(Action::Arrange(playlist::Arrange::Reverse));
    view.list.append(vec![root.join("song.mp3")]);
    view.apply(Action::Arrange(playlist::Arrange::Deduplicate));
    assert_eq!(view.list.current, 0);
    view.apply(Action::Edit(2, playlist::Edit::Up));
    assert_eq!(view.list.files, original);
    let unchanged = view.playback.as_ref().unwrap().snapshot();
    assert_eq!(unchanged.state, State::Paused);
    assert_eq!(unchanged.position, paused);
    view.apply(Action::Edit(0, playlist::Edit::MoveTo(2)));
    assert_eq!(view.list.current, 2);
    let moved = view.playback.as_ref().unwrap().snapshot();
    assert_eq!(moved.position, paused);
    assert_eq!(moved.state, State::Paused);
    view.apply(Action::Edit(2, playlist::Edit::MoveTo(0)));
    assert_eq!(view.list.files, original);
    view.apply(Action::Edit(0, playlist::Edit::Down));
    assert_eq!(view.list.current, 1);
    assert_eq!(view.playback.as_ref().unwrap().snapshot().position, paused);
    view.apply(Action::Edit(0, playlist::Edit::Next));
    assert_eq!(view.list.current, 0);
    assert_eq!(view.list.files[1], root.join("clip.mp4"));
    let position = Duration::from_secs(2);
    view.apply(Action::Seek {
        position,
        now: Duration::ZERO,
    });
    let sought = wait(&mut view, 0, &|s| s.position == position);
    assert_eq!(sought.primary.caption.as_deref(), Some("Second line"));
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(
        view.playback.as_ref().unwrap().snapshot().position,
        position
    );
    view.apply(Action::Speed(Speed::DOUBLE));
    view.apply(Action::Toggle);
    let resumed = wait(&mut view, 0, &|s| s.position > position);
    assert!(resumed.speed == Speed::DOUBLE);
    let clip = wait(&mut view, 1, &|s| s.frame.is_some());
    assert!(clip.tracks.has_video && !clip.music());
    assert!(clip.primary.caption.is_none());
    let plain = wait(&mut view, 2, &|s| s.position > Duration::ZERO);
    assert!(plain.music() && plain.tracks.cover.is_none());
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    assert!(clip.tracks.artwork.is_none() && plain.tracks.artwork.is_none());
    let ended = wait(&mut view, 2, &|s| s.state == State::Ended);
    assert_eq!(ended.position, Duration::from_secs(2));
    view.apply(Action::Toggle);
    wait(&mut view, 2, &|s| {
        s.state == State::Playing && s.position < Duration::from_secs(1)
    });
    view.apply(Action::Toggle);
    wait(&mut view, 2, &|s| s.state == State::Paused);
    view.apply(Action::Edit(2, playlist::Edit::Remove));
    wait(&mut view, 1, &|s| {
        s.state == State::Paused && s.frame.is_some()
    });
    view.apply(Action::Edit(1, playlist::Edit::Remove));
    wait(&mut view, 0, &|s| s.state == State::Paused && s.music());
    view.apply(Action::Edit(0, playlist::Edit::Remove));
    assert!(view.playback.is_none() && view.path.is_none());
}

#[test]
fn edits_track_the_selected_occurrence_and_never_remove_files() {
    use playlist::Edit;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a");
    std::fs::write(&path, b"fixture").unwrap();
    let mut view = PlayerView::with_files(vec![path.clone(), "b".into(), path.clone(), "c".into()]);
    view.list.current = 2;
    view.apply(Action::Edit(0, Edit::Next));
    assert_eq!(view.list.current, 1);
    assert_eq!(view.list.files[2], path);
    view.apply(Action::Edit(1, Edit::Down));
    assert_eq!(view.list.current, 2);
    view.apply(Action::Edit(3, Edit::Up));
    assert_eq!(view.list.current, 3);
    view.apply(Action::Edit(0, Edit::Remove));
    assert_eq!(view.list.current, 2);
    view.apply(Action::Edit(2, Edit::Keep));
    assert_eq!(view.list.files.as_slice(), std::slice::from_ref(&path));
    assert_eq!(view.list.current, 0);
    view.apply(Action::Edit(0, Edit::Remove));
    assert!(view.list.files.is_empty());
    assert!(view.path.is_none() && view.playback.is_none());
    assert_eq!(std::fs::read(path).unwrap(), b"fixture");
}

#[test]
#[ignore = "tools/test-tracks.sh supplies embedded and external languages"]
fn paused_subtitle_sync_dual_languages() {
    use crate::language::Language::*;
    let path = PathBuf::from(std::env::var_os("PLICO_TEST_TRACKS").unwrap())
        .with_file_name("Bilingual.mkv");
    let mut view = PlayerView::with_files(vec![path.clone()]);
    let mut check = |primary, secondary, external, explicit, expected: [Option<&str>; 2]| {
        view.settings.languages.subtitles = primary;
        view.settings.languages.secondary = secondary;
        view.settings.auto_subtitles = external;
        if explicit {
            view.list
                .remember_subtitles(vec![crate::subtitles::Attachment::primary(
                    path.with_file_name("Bilingual.en.srt"),
                )]);
        }
        view.open(path.clone(), Some((Duration::from_secs(2), false)));
        let started = std::time::Instant::now();
        loop {
            view.poll_updates();
            let s = view.playback.as_ref().unwrap().snapshot();
            assert_ne!(s.state, State::Failed, "{:?}", s.error);
            if s.state == State::Paused && s.position == Duration::from_secs(2) && s.frame.is_some()
            {
                let captions = [&s.primary, &s.secondary];
                assert_eq!(
                    captions.map(|c| c.track.is_some()),
                    expected.map(|c| c.is_some())
                );
                if captions.map(|c| c.caption.as_deref().and_then(|s| s.lines().next())) == expected
                {
                    break;
                }
            }
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "{:?} {:?}",
                s.primary.caption,
                s.secondary.caption
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        if expected.iter().all(Option::is_some) {
            let original = format!("{}\n字幕测试", expected[0].unwrap());
            let dual = format!("{original}\n{}\n字幕测试", expected[1].unwrap());
            copy_dialogue(&mut view, Some(&dual));
            let clean = copy_frame(&mut view, false);
            let both = copy_frame(&mut view, true);
            view.visibility.toggle(Lane::Secondary);
            copy_dialogue(&mut view, Some(&original));
            let primary = copy_frame(&mut view, true);
            assert!(both != primary && primary != clean && both != clean);
            view.visibility.toggle(Lane::Primary);
            copy_dialogue(&mut view, None);
            assert!(copy_frame(&mut view, true) == clean);
            view.visibility = Default::default();
        }
    };
    let en = Some("English");
    let zh = Some("Chinese");
    check(Some(Simplified), Some(English), true, false, [zh, en]);
    check(Some(Automatic), Some(English), true, false, [zh, en]);
    check(Some(English), Some(English), true, false, [en, None]);
    check(
        Some(English),
        Some(Chinese),
        false,
        false,
        [None, Some("First line, test")],
    );
    check(None, Some(English), true, false, [None, en]);
    check(None, None, true, false, [None, None]);
    check(None, Some(English), false, true, [en, None]);
}

#[test]
#[ignore = "run tools/test-tracks.sh with Vulkan rendering"]
fn paused_subtitle_sync() {
    let path = PathBuf::from(std::env::var_os("PLICO_TEST_TRACKS").unwrap());
    let mut view = PlayerView::default();
    view.open(
        path.with_file_name("silent.mkv"),
        Some((Duration::from_secs(2), false)),
    );
    let wait =
        |view: &mut PlayerView, ms: i32, at: u64, index: Option<usize>, expected: Option<&str>| {
            let start = std::time::Instant::now();
            loop {
                view.poll_updates();
                let s = view.playback.as_ref().unwrap().snapshot();
                assert_ne!(s.state, State::Failed, "{:?}", s.error);
                if s.state == State::Paused
                    && s.frame.is_some()
                    && s.position == Duration::from_secs(at)
                    && s.primary.timing.delay_ms == ms
                    && s.primary.track == index
                    && s.primary.caption.as_deref() == expected
                {
                    return;
                }
                assert!(
                    start.elapsed() < Duration::from_secs(4),
                    "at {:?}, delay {}, track {:?}, caption {:?}, error {:?}",
                    s.position,
                    s.primary.timing.delay_ms,
                    s.primary.track,
                    s.primary.caption,
                    s.error
                );
                std::thread::sleep(Duration::from_millis(8));
            }
        };
    let first = Some("First line, test\n字幕测试");
    let second = Some("Second chapter");
    wait(&mut view, 0, 2, None, None);
    view.apply(Action::Subtitle(crate::subtitles::Lane::Primary, Some(0)));
    wait(&mut view, 0, 2, Some(0), first);
    let chapter_key = |view: &mut PlayerView, key: &str| {
        let modifiers = if cfg!(target_os = "macos") {
            Modifiers::META
        } else {
            Modifiers::CONTROL
        };
        let event = KeyEvent::logical(plico::KeyPhase::Down, key, modifiers);
        view.on_unhandled_key(&event, Duration::ZERO)
    };
    assert!(chapter_key(&mut view, "ArrowRight"));
    wait(&mut view, 0, 5, Some(0), second);
    assert!(!chapter_key(&mut view, "ArrowRight"));
    assert!(chapter_key(&mut view, "ArrowLeft"));
    wait(&mut view, 0, 0, Some(0), None);
    view.apply(Action::Seek {
        position: Duration::from_secs(2),
        now: Duration::ZERO,
    });
    wait(&mut view, 0, 2, Some(0), first);
    view.apply(Action::Delay(crate::subtitles::Lane::Primary, Some(1500)));
    wait(&mut view, 1500, 2, Some(0), None);
    view.apply(Action::Delay(crate::subtitles::Lane::Primary, Some(-5000)));
    wait(&mut view, -3500, 2, Some(0), second);
    view.apply(Action::Open(vec![path.with_file_name("cues.srt")]));
    assert_eq!(
        view.path.as_deref(),
        Some(path.with_file_name("silent.mkv").as_path())
    );
    wait(&mut view, -3500, 2, Some(1), second);
    view.apply(Action::Delay(crate::subtitles::Lane::Primary, None));
    wait(&mut view, 0, 2, Some(1), first);
    view.apply(Action::Delay(crate::subtitles::Lane::Primary, Some(3000)));
    wait(&mut view, 3000, 2, Some(1), None);
    view.apply(Action::Seek {
        position: Duration::from_secs(5),
        now: Duration::ZERO,
    });
    wait(&mut view, 3000, 5, Some(1), first);
    view.apply(Action::Subtitle(crate::subtitles::Lane::Primary, None));
    wait(&mut view, 3000, 5, None, None);
    // A broken exact match must not mask the language-specific files.
    view.open(
        path.with_file_name("Show.01.mkv"),
        Some((Duration::from_secs(2), false)),
    );
    wait(&mut view, 0, 2, Some(2), Some("English\n字幕测试"));
    let snapshot = view.playback.as_ref().unwrap().snapshot();
    assert_eq!(snapshot.tracks.subtitles.len(), 4);
    assert!(snapshot.error.is_none(), "{:?}", snapshot.error);
    view.apply(Action::Subtitle(crate::subtitles::Lane::Primary, Some(3)));
    wait(&mut view, 0, 2, Some(3), Some("Chinese\n字幕测试"));
    let cycle = |view: &mut PlayerView, key| {
        assert!(view.on_unhandled_key(
            &KeyEvent::logical(plico::KeyPhase::Down, key, Modifiers::empty()),
            Duration::ZERO
        ));
    };
    cycle(&mut view, "s");
    wait(&mut view, 0, 2, None, None);
    cycle(&mut view, "s");
    wait(&mut view, 0, 2, Some(0), first);
    cycle(&mut view, "s");
    wait(&mut view, 0, 2, Some(2), Some("English\n字幕测试"));
    // Two queued presses must skip the broken subtitle and the primary lane.
    view.visibility.toggle(Lane::Secondary);
    cycle(&mut view, "g");
    cycle(&mut view, "g");
    let started = std::time::Instant::now();
    loop {
        view.poll_updates();
        let state = view.visible_snapshot().unwrap();
        view.playback_feedback(Duration::ZERO, &state);
        if state.secondary.track == Some(3)
            && view
                .notice
                .as_ref()
                .is_some_and(|(_, msg)| msg.ends_with(&state.tracks.subtitles[3].label))
        {
            assert!(
                view.notice
                    .as_ref()
                    .unwrap()
                    .1
                    .starts_with("Secondary subtitles (hidden)")
            );
            assert!(state.secondary.caption.is_none());
            assert_eq!(state.primary.track, Some(2));
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "{:?} {:?}",
            state.secondary.track,
            view.notice
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    view.visibility.toggle(Lane::Secondary);
    view.settings.auto_subtitles = false;
    view.settings.seek_seconds = 10;
    view.open(
        path.with_file_name("Show.01.mkv"),
        Some((Duration::from_secs(2), false)),
    );
    wait(&mut view, 0, 2, None, None);
    view.apply(Action::Subtitle(crate::subtitles::Lane::Primary, Some(3)));
    wait(&mut view, 0, 2, Some(3), Some("Chinese\n字幕测试"));
    for (key, at, caption) in [
        ("ArrowRight", 12, None),
        ("ArrowLeft", 2, Some("Chinese\n字幕测试")),
    ] {
        assert!(view.on_unhandled_key(
            &KeyEvent::logical(plico::KeyPhase::Down, key, Modifiers::empty()),
            Duration::ZERO
        ));
        wait(&mut view, 0, at, Some(3), caption);
    }
    use crate::language::Language;
    let open_show = |view: &mut PlayerView, language, external| {
        view.settings.auto_subtitles = external;
        view.settings.languages.subtitles = Some(language);
        view.open(
            path.with_file_name("Show.01.mkv"),
            Some((Duration::from_secs(2), false)),
        );
    };
    // The embedded stream is zho, the last sidecar is zh-Hans.
    open_show(&mut view, Language::Simplified, true);
    wait(&mut view, 0, 2, Some(3), Some("Chinese\n字幕测试"));
    view.apply(Action::Subtitle(crate::subtitles::Lane::Primary, Some(2)));
    wait(&mut view, 0, 2, Some(2), Some("English\n字幕测试"));
    open_show(&mut view, Language::Simplified, true);
    wait(&mut view, 0, 2, Some(3), Some("Chinese\n字幕测试"));
    open_show(&mut view, Language::Chinese, false);
    wait(&mut view, 0, 2, Some(0), first);
    view.open(
        path.with_file_name("forced.mkv"),
        Some((Duration::from_secs(2), false)),
    );
    wait(&mut view, 0, 2, Some(1), first);
    assert!(
        view.playback.as_ref().unwrap().snapshot().tracks.subtitles[0]
            .label
            .contains("Forced")
    );
    open_show(&mut view, Language::Traditional, true);
    wait(&mut view, 0, 2, Some(0), first);
    open_show(&mut view, Language::Japanese, true);
    wait(&mut view, 0, 2, None, None);
    // An unreadable preferred file falls back to the embedded Chinese stream.
    std::fs::write(path.with_file_name("Show.01.zh-Hans.SRT"), "").unwrap();
    open_show(&mut view, Language::Simplified, true);
    wait(&mut view, 0, 2, Some(0), first);
    view.settings.languages.subtitles = Some(Language::Automatic);
    view.settings.auto_subtitles = true;
    view.open(
        path.with_file_name("silent.mkv"),
        Some((Duration::from_secs(2), false)),
    );
    wait(&mut view, 0, 2, None, None);
}

#[test]
#[ignore = "run tools/test-music.sh with a private audio sink and Vulkan"]
fn paused_audio_sync() {
    let path = PathBuf::from(std::env::var_os("PLICO_TEST_MUSIC").unwrap()).join("sync.mkv");
    let mut view = PlayerView::default();
    let at = Duration::from_secs(1);
    let wait = |view: &mut PlayerView, ready: &dyn Fn(&Snapshot) -> bool| {
        let start = std::time::Instant::now();
        loop {
            view.poll_updates();
            let s = view.playback.as_ref().unwrap().snapshot();
            assert!(s.error.is_none(), "{:?}", s.error);
            if s.state == State::Paused && s.frame.is_some() && ready(&s) {
                return s;
            }
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "audio {:?}, delay {}, position {:?}",
                s.audio,
                s.audio_delay_ms,
                s.position
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    view.open(path.clone(), Some((at, false)));
    let initial = wait(&mut view, &|s| s.can_sync_audio());
    assert_eq!(initial.audio_delay_ms, 0);
    let second = initial.tracks.audio[1].index;
    let press = |view: &mut PlayerView, key| {
        assert!(view.on_unhandled_key(
            &KeyEvent::logical(plico::KeyPhase::Down, key, Modifiers::empty()),
            Duration::ZERO
        ));
    };
    press(&mut view, "a");
    press(&mut view, "a");
    // The later delay command serves as a barrier for the two switches.
    press(&mut view, "k");
    let switched = wait(&mut view, &|s| s.audio_delay_ms == 50);
    assert_eq!(switched.position, at);
    assert_eq!(switched.audio, initial.audio);
    view.playback_feedback(Duration::ZERO, &switched);
    assert_eq!(
        view.notice.as_ref().unwrap().1,
        format!("Audio · {}", initial.tracks.audio[0].label)
    );
    view.apply(Action::Audio(Some(second)));
    view.apply(Action::Speed(Speed::DOUBLE));
    let target = Duration::from_millis(1500);
    view.apply(Action::Seek {
        position: target,
        now: Duration::ZERO,
    });
    let updated = wait(&mut view, &|s| {
        s.audio == Some(second) && s.speed == Speed::DOUBLE && s.position == target
    });
    assert_eq!(updated.audio_delay_ms, 50);
    assert_eq!(updated.primary.timing.delay_ms, 0);
    view.apply(Action::Audio(None));
    wait(&mut view, &|s| s.audio.is_none());
    view.apply(Action::Audio(initial.audio));
    assert_eq!(
        wait(&mut view, &|s| s.audio == initial.audio).audio_delay_ms,
        50
    );
    press(&mut view, "j");
    press(&mut view, "j");
    assert_eq!(
        wait(&mut view, &|s| s.audio_delay_ms == -50).position,
        target
    );
    view.apply(Action::AudioDelay(None));
    wait(&mut view, &|s| s.audio_delay_ms == 0);
    view.apply(Action::AudioDelay(Some(12000)));
    wait(&mut view, &|s| s.audio_delay_ms == 10_000);
    view.apply(Action::AudioDelay(Some(-25000)));
    wait(&mut view, &|s| s.audio_delay_ms == -10_000);
    view.open(path, Some((at, false)));
    assert_eq!(wait(&mut view, &|s| s.position == at).audio_delay_ms, 0);
}

#[test]
#[ignore = "run tools/test-music.sh with a private audio sink"]
fn preferred_audio_follows_language_across_reordered_streams() {
    use crate::language::Language;
    let root = PathBuf::from(std::env::var_os("PLICO_TEST_MUSIC").unwrap());
    let mut player = PlayerView::default();
    player.settings.languages.audio = Language::Japanese;
    let wait = |player: &mut PlayerView, expected: i32| {
        let start = std::time::Instant::now();
        loop {
            player.poll_updates();
            let snapshot = player.playback.as_ref().unwrap().snapshot();
            assert_ne!(snapshot.state, State::Failed, "{:?}", snapshot.error);
            if snapshot.state == State::Paused && snapshot.audio == Some(expected) {
                return;
            }
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "expected {expected}, got {:?}, error {:?}",
                snapshot.audio,
                snapshot.error
            );
            std::thread::sleep(Duration::from_millis(8));
        }
    };
    player.open(
        root.join("english-first.mka"),
        Some((Duration::ZERO, false)),
    );
    wait(&mut player, 1);
    player.apply(Action::Audio(Some(0)));
    wait(&mut player, 0);
    player.open(
        root.join("japanese-first.mka"),
        Some((Duration::ZERO, false)),
    );
    wait(&mut player, 0);
    player.settings.languages.audio = Language::German;
    player.open(
        root.join("japanese-first.mka"),
        Some((Duration::ZERO, false)),
    );
    wait(&mut player, 1);
}
mod external_audio;

#[test]
#[ignore = "tools/test-tracks.sh supplies silent.mkv"]
fn paused_bookmark_shortcuts() {
    let file = PathBuf::from(std::env::var_os("PLICO_TEST_TRACKS").unwrap());
    let mut view = PlayerView::default();
    let at = Duration::from_millis(3721);
    view.open(file.with_file_name("silent.mkv"), Some((at, false)));
    wait(&mut view, &mut |s| {
        s.state == State::Paused && s.frame.is_some()
    });
    let modifiers = if cfg!(target_os = "macos") {
        Modifiers::META
    } else {
        Modifiers::CONTROL
    };
    let add = KeyEvent::logical(plico::KeyPhase::Down, "b", modifiers);
    for _ in 0..2 {
        assert!(view.on_unhandled_key(&add, Duration::ZERO));
    }
    assert_eq!(&*view.bookmarks.ticks, &[3721]);
    assert!(view.on_unhandled_key(
        &KeyEvent::logical(plico::KeyPhase::Down, "b", Modifiers::empty()),
        Duration::ZERO
    ));
    assert!(view.panel == Some(Panel::Bookmarks));
    let next = Duration::from_secs(8);
    view.apply(Action::Seek {
        position: next,
        now: Duration::ZERO,
    });
    wait(&mut view, &mut |s| s.position == next);
    view.apply(Action::Seek {
        position: Duration::from_millis(view.bookmarks.ticks[0]),
        now: Duration::ZERO,
    });
    wait(&mut view, &mut |s| {
        s.position == at && s.state == State::Paused
    });
    view.open(
        file.with_file_name("Show.01.mkv"),
        Some((Duration::ZERO, false)),
    );
    assert!(view.bookmarks.ticks.is_empty());
    view.open(
        file.with_file_name("silent.mkv"),
        Some((Duration::ZERO, false)),
    );
    assert_eq!(&*view.bookmarks.ticks, &[3721]);
}

#[test]
#[ignore = "tools/test-hdr.sh supplies the PQ ramp"]
fn hdr_ramps_paused_export() {
    use crate::playback::{ToneMap, VideoSettings};
    let path = PathBuf::from(std::env::var_os("PLICO_TEST_HDR").unwrap()).join("smpte2084.mp4");
    let mut view = PlayerView::default();
    let at = Duration::from_millis(80);
    view.open(path, Some((at, false)));
    wait(&mut view, &mut |s| {
        s.state == State::Paused && s.frame.is_some()
    });
    let original = capture_png(&mut view, (640, 360));
    for tone_map in [ToneMap::Bt2390, ToneMap::Auto] {
        view.apply(Action::Tool(VideoTool::VideoSettings(VideoSettings {
            tone_map,
            ..Default::default()
        })));
        wait(&mut view, &mut |s| {
            s.state == State::Paused
                && s.geometry.tone_map == tone_map
                && matches!(&s.frame,Some(Picture::Bitmap(image)) if (image.pixels()==original.as_slice())==(tone_map==ToneMap::Auto))
        });
        let png = capture_png(&mut view, (640, 360));
        let s = view.playback.as_ref().unwrap().snapshot();
        assert_eq!(s.position, at);
        assert_eq!(s.state, State::Paused);
        assert_eq!(png == original, tone_map == ToneMap::Auto);
        let Some(Picture::Bitmap(image)) = s.frame else {
            panic!()
        };
        assert_eq!(png, image.pixels());
    }
}
mod pacing;

mod angles;

#[test]
#[ignore = "run tools/test-video.sh with the one-second fixture"]
fn playlist_advances_respect_preferences_and_preserve_repeat_state() {
    use settings::AfterFile;
    let file = PathBuf::from(std::env::var_os("PLICO_TEST_VIDEO").unwrap());
    let mut view = PlayerView::with_files(vec![file; 3]);
    view.settings.after_file = AfterFile::Stop;
    view.set_gpu_context(None);
    wait(&mut view, &mut |s| s.state == State::Ended);
    assert_eq!(view.list.current, 0);
    assert!(view.apply(Action::Skip(true)));
    assert_eq!(view.list.current, 1);
    wait(&mut view, &mut |s| {
        s.state == State::Playing && s.frame.is_some()
    });

    // Duplicated paths represent separate entries. Explicit repeat retains the
    // session, including picture adjustments, even with auto-advance disabled.
    let epoch = view.input_epoch;
    view.list.repeat = playlist::Repeat::One;
    view.apply(Action::Tool(VideoTool::VideoSettings(
        crate::playback::VideoSettings {
            turns: 1,
            ..Default::default()
        },
    )));
    wait(&mut view, &mut |s| {
        s.position >= Duration::from_millis(650) && s.geometry.turns == 1
    });
    wait(&mut view, &mut |s| {
        s.state == State::Playing && s.position < Duration::from_millis(500)
    });
    let state = view.playback.as_ref().unwrap().snapshot();
    assert_eq!(view.list.current, 1);
    assert_eq!(view.input_epoch, epoch);
    assert_eq!(state.geometry.turns, 1);
    assert_eq!(state.frame.unwrap().dimensions(), [720, 1280]);

    view.list.repeat = playlist::Repeat::Off;
    view.settings.after_file = AfterFile::PauseNext;
    wait(&mut view, &mut |s| {
        s.state == State::Paused && s.frame.is_some()
    });
    assert_eq!(view.list.current, 2);
    let state = view.playback.as_ref().unwrap().snapshot();
    assert!(!state.wants_playback);
    assert_eq!(state.position, Duration::ZERO);
    assert_eq!(state.geometry.turns, 0);
    assert!(view.apply(Action::Toggle));
    wait(&mut view, &mut |s| s.state == State::Ended);
    assert_eq!(view.list.current, 2);
}

#[test]
#[ignore = "run tools/test-music.sh with the private audio sink"]
fn repeat_preserves_audio_and_caption_timing() {
    let dir = PathBuf::from(std::env::var_os("PLICO_TEST_MUSIC").unwrap());
    let path = dir.join("sync.mkv");
    let mut view = PlayerView::with_files(vec![path.clone()]);
    view.list.repeat = playlist::Repeat::All;
    view.open(path, Some((Duration::from_millis(1200), false)));
    wait(&mut view, &mut |s| {
        s.state == State::Paused && s.frame.is_some()
    });
    let snapshot = view.playback.as_ref().unwrap().snapshot();
    let second = snapshot.tracks.audio[1].index;
    view.apply(Action::Audio(Some(second)));
    view.apply(Action::AudioDelay(Some(50)));
    view.apply(Action::Open(vec![dir.join("song.lrc")]));
    view.apply(Action::Delay(Lane::Primary, Some(150)));
    wait(&mut view, &mut |s| {
        s.audio == Some(second) && s.primary.caption.as_deref() == Some("First line")
    });
    view.apply(Action::Toggle);
    wait(&mut view, &mut |s| {
        s.state == State::Playing && (250..800).contains(&s.position.as_millis())
    });
    let repeated = view.playback.as_ref().unwrap().snapshot();
    assert_eq!(repeated.audio, Some(second));
    assert_eq!(repeated.audio_delay_ms, 50);
    assert_eq!(repeated.primary.timing.delay_ms, 150);
    assert_eq!(repeated.primary.caption.as_deref(), Some("First line"));
    assert!(repeated.error.is_none());
}

#[test]
#[ignore = "run tools/test-video.sh with the one-second fixture"]
fn sleep_timer_playback_survives_skip_pause_and_replay() {
    use sleep::Mode;
    let file = PathBuf::from(std::env::var_os("PLICO_TEST_VIDEO").unwrap());
    let mut view = PlayerView::with_files(vec![file; 3]);
    view.set_gpu_context(None);
    wait(&mut view, &mut |s| s.state == State::Playing);
    view.apply(Action::Sleep(Mode::Minutes(15)));
    view.apply(Action::Skip(true));
    wait(&mut view, &mut |s| s.state == State::Playing);
    assert_eq!(view.list.current, 1);
    assert_eq!(view.sleep.mode, Mode::Minutes(15));
    let mini = view.pip_factory(std::sync::Arc::new(plico::SystemClock::default()))(
        plico_desktop::initial_window_resource_key(1),
        &plico_desktop::WindowOptions::new(),
    )
    .unwrap();
    view.sleep = sleep::Timer::after(Mode::Minutes(15), Duration::ZERO, None).unwrap();
    wait(&mut view, &mut |s| s.state == State::Paused);
    assert_eq!(view.sleep.mode, Mode::Off);
    view.poll_updates();
    assert!(view.pip.active());
    assert_eq!(view.pip.test_state(), State::Paused);
    drop(mini);

    // Expiry must revoke an automatic resume even if already paused by hiding.
    let player = view.playback.as_ref().unwrap();
    player.set_playing(true);
    player.set_hidden(true);
    view.sleep = sleep::Timer::after(Mode::Minutes(15), Duration::ZERO, None).unwrap();
    assert!(view.poll_timer());
    let player = view.playback.as_ref().unwrap();
    player.set_hidden(false);
    player.seek(Duration::from_millis(400));
    wait(&mut view, &mut |s| s.position >= Duration::from_millis(400));
    assert_eq!(
        view.playback.as_ref().unwrap().snapshot().state,
        State::Paused
    );

    view.list.repeat = playlist::Repeat::One;
    view.apply(Action::Sleep(Mode::End));
    view.apply(Action::Toggle);
    wait(&mut view, &mut |s| s.state == State::Ended);
    view.poll_updates();
    assert_eq!(view.sleep.mode, Mode::Off);
    assert_eq!(view.list.current, 1);
    assert!(view.hold_end);
    assert!(view.list.repeat == playlist::Repeat::One);
    view.list.repeat = playlist::Repeat::Off;
    view.apply(Action::Toggle);
    wait(&mut view, &mut |s| s.state == State::Playing);
    wait(&mut view, &mut |s| s.state == State::Ended);
    assert_eq!(view.list.current, 2);
}

#[test]
#[ignore = "tools/test-video.sh supplies a 720x576 PAL fixture with 64:45 pixels"]
fn anamorphic_pal_frame_and_png_agree_after_manual_aspect_and_rotation() {
    let mut view = PlayerView::default();
    let file = PathBuf::from(std::env::var_os("PLICO_TEST_PAL").unwrap());
    view.open(file, Some((Duration::ZERO, false)));
    wait(&mut view, &mut |s| {
        s.frame.is_some() && s.state == State::Paused
    });
    for (aspect, turns, expected) in [
        (crate::playback::Aspect::Original, 0, [1024, 576]),
        (crate::playback::Aspect::Classic, 0, [768, 576]),
        (crate::playback::Aspect::Classic, 1, [576, 768]),
        (crate::playback::Aspect::Original, 1, [576, 1024]),
    ] {
        let settings = crate::playback::VideoSettings {
            aspect,
            turns,
            ..Default::default()
        };
        view.apply(Action::Tool(VideoTool::VideoSettings(settings)));
        wait(&mut view, &mut |s| {
            s.geometry == settings && s.frame.as_ref().is_some_and(|f| f.dimensions() == expected)
        });
        capture_png(&mut view, expected.into());
    }
}

#[test]
#[ignore = "tools/test-video.sh supplies a non-square pixel test pattern"]
fn anime4k_paused_png_tracks_the_selected_model() {
    use crate::playback::{Anime4k, VideoSettings};
    let mut view = PlayerView::default();
    let path = PathBuf::from(std::env::var_os("PLICO_TEST_PAL").unwrap());
    view.open(path, Some((Duration::ZERO, false)));
    wait(&mut view, &mut |s| {
        s.state == State::Paused && s.frame.is_some()
    });
    let original = capture_png(&mut view, (1024, 576));
    let mut previous = Vec::new();
    for anime4k in [
        Anime4k::Light,
        Anime4k::Balanced,
        Anime4k::Quality,
        Anime4k::Off,
    ] {
        let settings = VideoSettings {
            anime4k,
            ..Default::default()
        };
        view.apply(Action::Tool(VideoTool::VideoSettings(settings)));
        wait(&mut view, &mut |s| {
            s.state == State::Paused && s.geometry == settings
        });
        let state = view.playback.as_ref().unwrap().snapshot();
        assert_eq!(state.position, Duration::ZERO);
        if anime4k == Anime4k::Off {
            assert!(capture_png(&mut view, (1024, 576)) == original);
        } else {
            let pixels = capture_png(&mut view, (2048, 1152));
            assert!(
                matches!(state.frame, Some(Picture::Bitmap(image)) if image.pixels() == pixels)
            );
            if !previous.is_empty() {
                let changed = pixels
                    .iter()
                    .zip(&previous)
                    .filter(|(a, b)| a.abs_diff(**b) > 2)
                    .count();
                assert!(changed > 1000, "only {changed} channel values changed");
            }
            previous = pixels;
        }
    }
}

#[test]
#[ignore = "tools/test-music.sh generates reordered audio and subtitle streams"]
fn queue_languages_follow_tags_across_episodes() {
    use crate::language::Language;
    let root = PathBuf::from(std::env::var_os("PLICO_TEST_MUSIC").unwrap());
    let first = root.join("episode1.mkv");
    let second = root.join("episode2.mkv");
    let mut view = PlayerView::default();
    view.list.replace(vec![first.clone(), second.clone()]);
    view.settings.languages.audio = Language::English;
    view.settings.languages.subtitles = None;
    view.settings.after_file = settings::AfterFile::PauseNext;
    view.open(first, Some((Duration::ZERO, false)));
    wait(&mut view, &mut |s| {
        s.state == State::Paused && s.audio == Some(1)
    });
    view.apply(Action::Audio(Some(2)));
    view.apply(Action::Subtitle(Lane::Primary, Some(0)));
    view.apply(Action::Subtitle(Lane::Secondary, Some(1)));
    wait(&mut view, &mut |s| {
        s.audio == Some(2) && s.primary.track == Some(0) && s.secondary.track == Some(1)
    });
    let state = view.playback.as_ref().unwrap().snapshot();
    view.apply(Action::QueueLanguages(tracks::QueueLanguages::selected(
        &state,
    )));
    view.advance_playlist(true);
    wait(&mut view, &mut |s| {
        s.state == State::Paused && s.frame.is_some()
    });
    let next = view.playback.as_ref().unwrap().snapshot();
    assert_eq!(view.list.current, 1);
    assert_eq!(next.audio, Some(1));
    assert_eq!(next.primary.track, Some(1));
    assert_eq!(next.secondary.track, Some(0));
    assert_eq!(next.tracks.audio[0].language, Some(Language::Japanese));
    assert_eq!(next.tracks.subtitles[1].language, Some(Language::Chinese));
    assert_eq!(next.tracks.subtitles[0].language, Some(Language::English));
    view.list.replace(vec![second.clone()]);
    view.open(second, Some((Duration::ZERO, false)));
    wait(&mut view, &mut |s| {
        s.state == State::Paused && s.frame.is_some()
    });
    let reset = view.playback.as_ref().unwrap().snapshot();
    assert_eq!(reset.audio, Some(2));
    assert!(!reset.has_subtitles());
}

#[test]
#[ignore = "tools/test-fields.sh supplies a top-field-first recording"]
fn deinterlace_fields_paused_export() {
    use crate::playback::{Deinterlace, VideoSettings};
    let path = PathBuf::from(std::env::var_os("PLICO_TEST_FIELDS").unwrap()).join("tff.mkv");
    let mut view = PlayerView::default();
    view.open(path, Some((Duration::ZERO, false)));
    wait(&mut view, &mut |s| {
        s.state == State::Paused && s.frame.is_some()
    });
    let initial = view.playback.as_ref().unwrap().snapshot();
    for (deinterlace, expected) in [
        (Deinterlace::Off, [false, true]),
        (Deinterlace::Bottom, [true, true]),
        (Deinterlace::Auto, [false, false]),
    ] {
        view.apply(Action::Tool(VideoTool::VideoSettings(VideoSettings {
            deinterlace,
            ..Default::default()
        })));
        let rows = |pixels: &[u8]| [120, 121].map(|y| pixels[(320 * y + 160) * 4] > 128);
        wait(&mut view, &mut |s| {
            s.geometry.deinterlace == deinterlace
                && matches!(&s.frame,Some(Picture::Bitmap(image)) if rows(image.pixels()) == expected)
        });
        assert_eq!(rows(&capture_png(&mut view, (320, 240))), expected);
        let snapshot = view.playback.as_ref().unwrap().snapshot();
        assert_eq!(snapshot.state, State::Paused);
        assert_eq!(snapshot.position, initial.position);
    }
}

#[test]
#[ignore = "run tools/test-tracks.sh"]
fn media_tracks_search_chapters_while_paused() {
    use plico_tree::{Size, TreeTester};
    let path = PathBuf::from(std::env::var_os("PLICO_TEST_TRACKS").unwrap());
    let mut view = PlayerView::default();
    view.open(path, Some((Duration::from_secs(2), false)));
    wait(&mut view, &mut |s| {
        s.frame.is_some() && s.state == State::Paused
    });
    let primary = if cfg!(target_os = "macos") {
        Modifiers::META
    } else {
        Modifiers::CONTROL
    };
    assert!(view.on_unhandled_key(
        &KeyEvent::logical(plico::KeyPhase::Down, "g", primary),
        Duration::ZERO
    ));
    let mut app = TreeTester::with_viewport(view, Size::new(1000., 650.));
    app.frame();
    assert!(app.has_text("Current   1"));
    app.type_text("mai");
    app.press_key("Enter");
    wait(app.view_mut(), &mut |s| {
        s.position == Duration::from_secs(5) && s.state == State::Paused
    });
    app.source.request_rebuild();
    app.frame();
    assert!(app.has_text("Current   2"));
    app.click("Loop chapter");
    wait(app.view_mut(), &mut |s| {
        s.state == State::Paused
            && s.region
                == crate::playback::Loop::Range(Duration::from_secs(5), Duration::from_secs(16))
    });
    app.source.request_rebuild();
    app.frame();
    app.click("Clear chapter loop");
    wait(app.view_mut(), &mut |s| {
        s.region == crate::playback::Loop::Off
    });
    app.click("Search chapters");
    app.press_key("Escape");
    app.click("Intro");
    wait(app.view_mut(), &mut |s| {
        s.position.is_zero() && s.state == State::Paused
    });
}

#[test]
#[ignore = "run tools/test-tracks.sh"]
fn media_tracks_seek_history_keeps_pause_and_skips_automatic_seeks() {
    let path = PathBuf::from(std::env::var_os("PLICO_TEST_TRACKS").unwrap());
    let mut view = PlayerView::default();
    let s = Duration::from_secs;
    let open = |v: &mut PlayerView| {
        v.open(path.clone(), Some((s(2), false)));
        wait(v, &mut |state| {
            state.frame.is_some() && state.state == State::Paused && state.position == s(2)
        });
        assert_eq!(v.visible_snapshot().unwrap().seek_targets, [None, None]);
    };
    let press = |v: &mut PlayerView, key| {
        assert!(v.on_unhandled_key(
            &KeyEvent::logical(plico::KeyPhase::Down, key, Modifiers::ALT),
            Duration::ZERO
        ))
    };
    let at = |v: &mut PlayerView, pos, back: Option<u64>, forward: Option<u64>| {
        wait(v, &mut |state| {
            state.state == State::Paused
                && state.position == s(pos)
                && state.seek_targets == [back.map(s), forward.map(s)]
        })
    };
    open(&mut view);
    for position in [s(5), s(9)] {
        view.apply(Action::Seek {
            position,
            now: Duration::ZERO,
        });
    }
    at(&mut view, 9, Some(5), None);
    press(&mut view, "ArrowLeft");
    press(&mut view, "ArrowLeft");
    at(&mut view, 2, None, Some(5));
    press(&mut view, "ArrowRight");
    at(&mut view, 5, Some(2), Some(9));
    view.apply(Action::Tool(VideoTool::LoopRange(s(3), s(6))));
    at(&mut view, 3, Some(2), Some(9));
    view.apply(Action::Seek {
        position: s(8),
        now: Duration::ZERO,
    });
    at(&mut view, 8, Some(3), None);
    assert_eq!(
        view.visible_snapshot().unwrap().region,
        crate::playback::Loop::Off
    );
    press(&mut view, "ArrowLeft");
    at(&mut view, 3, Some(2), Some(8));
    open(&mut view);
}
