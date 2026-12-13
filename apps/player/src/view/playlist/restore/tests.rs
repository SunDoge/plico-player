use super::*;
use plico_platform::app_dirs::AppDirectories;
use std::{fs, time::Instant};

fn prefs(root: &Path) -> Preferences {
    Preferences::new(&AppDirectories::isolated(root, root))
}

#[test]
fn missing_occurrences_remap_current_subtitles_and_shuffle() {
    let dir = tempfile::tempdir().unwrap();
    let store = prefs(dir.path());
    let movie = dir.path().join("movie.mp4");
    let missing = dir.path().join("gone.mp4");
    let sub = dir.path().join("extra.srt");
    fs::write(&movie, []).unwrap();
    fs::write(&sub, []).unwrap();
    let mut queue = Playlist::default();
    queue.replace(vec![missing.clone(), movie.clone(), missing, movie.clone()]);
    queue.choose(2);
    queue.toggle_shuffle();
    queue.shuffle.as_mut().unwrap().queue_next(3);
    queue
        .subtitles
        .insert(3, vec![Attachment::primary(sub.clone())]);
    let xml = dir.path().join("alternate.xml");
    fs::write(&xml, []).unwrap();
    queue.danmaku.insert(3, xml.clone());
    queue.angles.insert(
        3,
        serde_json::from_str(r#"{"index":1,"label":"Audience"}"#).unwrap(),
    );
    queue.danmaku.insert(1, dir.path().join("missing.xml"));
    let dub = dir.path().join("dub.flac");
    fs::write(&dub, []).unwrap();
    queue.audio.insert(
        3,
        crate::playback::Soundtracks {
            files: vec![dub.clone()],
            delay_ms: 100,
            ..Default::default()
        },
    );
    store.set(KEY, &queue).unwrap();
    let mut loaded = load(&store).unwrap().unwrap();
    assert_eq!(loaded.files, [movie.clone(), movie]);
    assert_eq!(loaded.angles.keys().copied().collect::<Vec<_>>(), [1]);
    assert_eq!(loaded.current, 1);
    assert_eq!(loaded.current_subtitles(), [Attachment::primary(sub)]);
    assert_eq!(loaded.danmaku, BTreeMap::from([(1, xml)]));
    assert_eq!(loaded.audio.len(), 1);
    assert_eq!(loaded.audio[&1].files, [dub]);
    assert_eq!(loaded.audio[&1].delay_ms, 100);
    assert!(loaded.shuffled());
    assert_eq!(loaded.step(true), Some(0));
}

#[test]
fn reject_mixed_queues_and_invalid_indices() {
    let dir = tempfile::tempdir().unwrap();
    let store = prefs(dir.path());
    let mut queue = Playlist::default();
    queue.replace(vec![
        dir.path().join("test.mp4"),
        "https://example.test/secret.mp4".into(),
    ]);
    assert!(!queue.restorable());
    store.set(KEY, &queue).unwrap();
    assert!(load(&store).is_err());
    queue.files.pop();
    queue.current = 1;
    assert!(!queue.restorable());
    queue.current = 0;
    queue.subtitles.insert(
        0,
        vec![Attachment::primary("https://example.test/file.srt".into())],
    );
    assert!(!queue.restorable());
}

fn await_frame(view: &mut PlayerView, at: Duration) {
    let start = Instant::now();
    loop {
        view.poll_updates();
        assert!(view.load_error.is_none(), "{:?}", view.load_error);
        assert!(start.elapsed() < Duration::from_secs(8));
        if let Some(p) = &view.playback {
            let state = p.snapshot();
            assert!(state.error.is_none(), "{:?}", state.error);
            if state.frame.is_some() && state.state == State::Paused && state.position == at {
                return;
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
#[ignore = "tools/test-video.sh generates a seekable long clip"]
fn playlist_clean_restart() {
    let movie = PathBuf::from(std::env::var_os("PLICO_TEST_RESTART").unwrap());
    let dir = tempfile::tempdir().unwrap();
    let store = || prefs(dir.path());
    let mut view = PlayerView::default().with_store(store());
    assert!(!view.settings.restore_playlist);
    view.apply(Action::Settings(settings::Settings {
        restore_playlist: true,
        ..view.settings
    }));
    view.list.replace(vec![movie.clone(); 3]);
    view.list.choose(1);
    view.list.repeat = Repeat::All;
    view.list.toggle_shuffle();
    let next = view.list.shuffle.as_ref().unwrap().next();
    let sub = dir.path().join("external.srt");
    fs::write(&sub, "1\n00:00:00,000 --> 00:00:12,000\nrestored\n").unwrap();
    view.list.remember_subtitles(vec![Attachment::primary(sub)]);
    let at = Duration::from_secs(5);
    #[cfg(target_os = "linux")]
    let renderer = std::env::var_os("PLICO_TEST_GPU").map(|_| crate::gpu::tests::renderer());
    #[cfg(target_os = "linux")]
    if let Some(renderer) = &renderer {
        view.gpu = Some(renderer.external_gpu_context());
        view.wake = Some(std::sync::Arc::new(|| {}));
    }
    view.open(movie.clone(), Some((at, false)));
    await_frame(&mut view, at);
    let mut picture = crate::playback::VideoSettings {
        turns: 1,
        mirror: true,
        ..Default::default()
    }
    .select_region([[0.125, 0.125], [0.875, 0.875]])
    .unwrap();
    picture.zoom = picture.zoom.resized(175, [0.25, -0.2]);
    picture.color.brightness = -15;
    view.apply(Action::Tool(VideoTool::VideoSettings(picture)));
    crate::view::tests::wait(&mut view, &mut |s| s.geometry == picture);
    let before = view.playback.as_ref().unwrap().snapshot();
    let size = before.frame.as_ref().unwrap().dimensions();
    assert!(size[0] < size[1]);
    let pixels = match before.frame {
        Some(Picture::Bitmap(_)) => Some(crate::view::tests::copy_frame(&mut view, false)),
        _ => None,
    };
    view.apply(Action::Delay(Lane::Primary, Some(350)));
    crate::view::tests::wait(&mut view, &mut |s| s.primary.timing.delay_ms == 350);
    view.poll_updates();
    #[cfg(target_os = "linux")]
    if renderer.is_some() {
        assert!(matches!(
            view.playback.as_ref().unwrap().snapshot().frame,
            Some(Picture::External(_))
        ));
        view.set_gpu_context(None);
        assert!(view.playback.is_none());
    }
    drop(view);

    let mut restored = PlayerView::default().with_store(store());
    restored.set_gpu_context(None);
    await_frame(&mut restored, at);
    assert_eq!(
        restored
            .playback
            .as_ref()
            .unwrap()
            .snapshot()
            .primary
            .timing
            .delay_ms,
        350
    );
    let first = restored.playback.as_ref().unwrap().snapshot();
    assert!(first.geometry == picture);
    assert_eq!(first.frame.as_ref().unwrap().dimensions(), size);
    if let Some(pixels) = pixels {
        let after = crate::view::tests::copy_frame(&mut restored, false);
        assert_eq!(pixels.len(), after.len());
        // A fresh renderer can round 8-bit samples one level differently.
        let max_delta = pixels
            .iter()
            .zip(&after)
            .map(|(x, y)| x.abs_diff(*y))
            .max()
            .unwrap();
        assert!(
            max_delta <= 1,
            "restored frame changed by {max_delta} levels"
        );
    }
    assert_eq!(restored.list.current, 1);
    assert_eq!(restored.list.files, vec![movie.clone(); 3]);
    assert!(restored.list.repeat == Repeat::All);
    assert_eq!(restored.list.shuffle.as_ref().unwrap().next(), next);
    assert_eq!(
        restored
            .playback
            .as_ref()
            .unwrap()
            .snapshot()
            .primary
            .caption
            .as_deref(),
        Some("restored")
    );
    restored.apply(Action::Edit(1, Edit::Down));
    assert!(restored.list.current_picture() == picture);
    restored.list.choose(1);
    restored.open(movie.clone(), Some((at, false)));
    await_frame(&mut restored, at);
    assert_eq!(
        restored
            .playback
            .as_ref()
            .unwrap()
            .snapshot()
            .frame
            .unwrap()
            .dimensions(),
        [320, 180]
    );
    restored.list.choose(2);
    restored.open(movie.clone(), Some((at, false)));
    await_frame(&mut restored, at);
    assert!(restored.playback.as_ref().unwrap().snapshot().geometry == picture);
    restored.apply(Action::Tool(VideoTool::VideoSettings(Default::default())));
    crate::view::tests::wait(&mut restored, &mut |s| s.geometry == Default::default());
    restored.poll_updates();
    assert!(restored.list.pictures.is_empty());
    drop(restored);

    let mut explicit = PlayerView::with_files(vec![movie.clone()]).with_store(store());
    explicit.set_gpu_context(None);
    assert_eq!(explicit.list.files, [movie]);
    assert!(explicit.queue_task.is_none());
    explicit.apply(Action::ClearHistory);
    drop(explicit);
    assert!(load(&store()).unwrap().is_none());
}

#[test]
#[ignore = "tools/test-music.sh supplies a bilingual video"]
fn queue_languages_roundtrip_overrides() {
    let dir = PathBuf::from(std::env::var_os("PLICO_TEST_MUSIC").unwrap());
    let movie = dir.join("episode1.mkv");
    let list = dir.join("bilingual.m3u8");
    let mut view = PlayerView::default();
    view.list.replace(vec![movie.clone(), movie.clone()]);
    view.settings.languages.subtitles = None;
    view.open(movie.clone(), Some((Duration::ZERO, false)));
    await_frame(&mut view, Duration::ZERO);
    view.apply(Action::Subtitle(Lane::Primary, Some(0)));
    view.apply(Action::Subtitle(Lane::Secondary, Some(1)));
    view.apply(Action::Delay(Lane::Primary, Some(200)));
    view.apply(Action::Delay(Lane::Secondary, Some(-100)));
    view.apply(Action::SwapSubtitles);
    crate::view::tests::wait(&mut view, &mut |s| {
        s.primary.track == Some(1) && s.secondary.track == Some(0)
    });
    view.poll_updates();
    view.apply(Action::Edit(0, Edit::Down));
    files::save(&list, &view.list.snapshot()).unwrap();
    let saved = fs::read_to_string(&list).unwrap();
    assert_eq!(saved.matches("#PLICO-CAPTIONS:").count(), 1);
    drop(view);

    let mut next = PlayerView::default();
    next.settings.languages.subtitles = None;
    next.install_files(files::expand(vec![list]).unwrap(), false);
    crate::view::tests::wait(&mut next, &mut |s| s.frame.is_some());
    assert!(!next.playback.as_ref().unwrap().snapshot().has_subtitles());
    next.list.choose(1);
    next.open(movie.clone(), Some((Duration::ZERO, false)));
    await_frame(&mut next, Duration::ZERO);
    let s = next.playback.as_ref().unwrap().snapshot();
    assert_eq!(s.primary.track, Some(1));
    assert_eq!(s.secondary.track, Some(0));
    assert_eq!(s.primary.timing.delay_ms, -100);
    assert_eq!(s.secondary.timing.delay_ms, 200);
    next.apply(Action::Subtitle(Lane::Secondary, None));
    crate::view::tests::wait(&mut next, &mut |s| s.secondary.track.is_none());
    next.poll_updates();
    next.settings.languages.secondary = Some(crate::language::Language::Chinese);
    next.open(movie, Some((Duration::ZERO, false)));
    await_frame(&mut next, Duration::ZERO);
    assert!(
        next.playback
            .as_ref()
            .unwrap()
            .snapshot()
            .secondary
            .track
            .is_none()
    );
}

#[test]
#[ignore = "tools/test-music.sh supplies a bilingual video"]
fn queue_languages_missing_attachment_resets_timing() {
    let dir = PathBuf::from(std::env::var_os("PLICO_TEST_MUSIC").unwrap());
    let movie = dir.join("episode1.mkv");
    let sub = dir.join("manual.srt");
    let list = dir.join("fallback.m3u8");
    fs::write(&sub, "1\n00:00:00,000 --> 00:00:02,000\nExternal\n").unwrap();
    let mut view = PlayerView::default();
    view.list.replace(vec![movie.clone()]);
    view.list
        .remember_subtitles(vec![Attachment::primary(sub.clone())]);
    view.open(movie.clone(), Some((Duration::ZERO, false)));
    await_frame(&mut view, Duration::ZERO);
    let state = view.playback.as_ref().unwrap().snapshot();
    let index = state.primary.track.unwrap();
    assert!(state.tracks.subtitles[index].external.is_some());
    view.apply(Action::Charset(
        Lane::Primary,
        index,
        Some(encoding_rs::GBK),
    ));
    view.apply(Action::Delay(Lane::Primary, Some(750)));
    crate::view::tests::wait(&mut view, &mut |s| s.primary.timing.delay_ms == 750);
    view.poll_updates();
    files::save(&list, &view.list.snapshot()).unwrap();
    drop(view);

    let mut restored = PlayerView::default();
    restored.install_files(files::expand(vec![list.clone()]).unwrap(), false);
    crate::view::tests::wait(&mut restored, &mut |s| s.frame.is_some());
    let state = restored.playback.as_ref().unwrap().snapshot();
    assert_eq!(state.primary.timing.delay_ms, 750);
    assert_eq!(
        state.tracks.subtitles[state.primary.track.unwrap()].charset,
        Some(encoding_rs::GBK)
    );
    drop(restored);

    fs::remove_file(sub).unwrap();
    let mut fallback = PlayerView::default();
    fallback.settings.languages.subtitles = Some(crate::language::Language::Chinese);
    fallback.install_files(files::expand(vec![list]).unwrap(), false);
    crate::view::tests::wait(&mut fallback, &mut |s| s.frame.is_some());
    let state = fallback.playback.as_ref().unwrap().snapshot();
    assert_eq!(state.primary.track, Some(0));
    assert_eq!(state.primary.timing, crate::subtitles::Timing::default());
    assert!(state.tracks.subtitles[0].charset.is_none());
}

#[test]
#[ignore = "tools/test-music.sh supplies reordered audio and caption streams"]
fn queue_languages_restore_after_remux() {
    use crate::language::Language;
    use crate::view::tests::wait;
    let fixtures = PathBuf::from(std::env::var_os("PLICO_TEST_MUSIC").unwrap());
    let dir = tempfile::tempdir().unwrap();
    let movie = dir.path().join("movie.mkv");
    let list = dir.path().join("audio.m3u8");
    fs::copy(fixtures.join("episode1.mkv"), &movie).unwrap();
    let mut view = PlayerView::default();
    view.settings.languages.audio = Language::English;
    view.list.replace(vec![movie.clone(); 3]);
    view.open(movie.clone(), Some((Duration::ZERO, false)));
    await_frame(&mut view, Duration::ZERO);
    assert_eq!(view.playback.as_ref().unwrap().snapshot().audio, Some(1));
    view.apply(Action::Audio(Some(2)));
    view.apply(Action::AudioDelay(Some(150)));
    view.apply(Action::Subtitle(Lane::Primary, Some(0)));
    view.apply(Action::Delay(Lane::Primary, Some(-250)));
    wait(&mut view, &mut |s| {
        s.audio == Some(2) && s.audio_delay_ms == 150 && s.primary.timing.delay_ms == -250
    });
    view.poll_updates();
    view.list.choose(1);
    view.open(movie.clone(), Some((Duration::ZERO, false)));
    await_frame(&mut view, Duration::ZERO);
    view.apply(Action::Audio(None));
    wait(&mut view, &mut |s| s.audio.is_none());
    view.poll_updates();
    files::save(&list, &view.list.snapshot()).unwrap();
    let store = prefs(dir.path());
    store.set(KEY, &view.list).unwrap();
    let restored = load(&store).unwrap().unwrap();
    assert_eq!(restored.audio, view.list.audio);
    assert_eq!(restored.audio.len(), 2);
    drop(view);

    // Replace the file atomically, without modifying any open decoder's input.
    let replacement = dir.path().join("replacement.mkv");
    fs::copy(fixtures.join("episode2.mkv"), &replacement).unwrap();
    fs::rename(&replacement, &movie).unwrap();
    let mut next = PlayerView::default();
    next.settings.languages.audio = Language::English;
    next.settings.languages.subtitles = None;
    next.install_files(files::expand(vec![list.clone()]).unwrap(), false);
    wait(&mut next, &mut |s| s.frame.is_some());
    let state = next.playback.as_ref().unwrap().snapshot();
    assert_eq!(state.audio, Some(1));
    assert_eq!(state.tracks.audio[0].language, Some(Language::Japanese));
    assert_eq!(state.audio_delay_ms, 150);
    assert_eq!(state.primary.track, Some(1));
    assert_eq!(state.primary.timing.delay_ms, -250);
    for (i, expected) in [(1, None), (2, Some(2))] {
        next.select(i);
        wait(&mut next, &mut |s| s.frame.is_some());
        let s = next.playback.as_ref().unwrap().snapshot();
        assert_eq!(s.audio, expected);
        assert_eq!(s.audio_delay_ms, 0);
    }
    drop(next);

    // A different file has streams at the same indices, but none of the
    // original labels. Keep its own defaults and discard the old delays.
    fs::copy(fixtures.join("sync.mkv"), &replacement).unwrap();
    fs::rename(&replacement, &movie).unwrap();
    let mut fallback = PlayerView::default();
    fallback.install_files(files::expand(vec![list]).unwrap(), false);
    wait(&mut fallback, &mut |s| s.frame.is_some());
    let state = fallback.playback.as_ref().unwrap().snapshot();
    assert!(state.audio.is_some());
    assert_eq!(state.audio_delay_ms, 0);
    assert_eq!(state.primary.timing.delay_ms, 0);
}

#[test]
fn bad_picture_parameters_do_not_drop_the_queue() {
    use crate::playback::VideoSettings;
    let dir = tempfile::tempdir().unwrap();
    let movie = dir.path().join("movie.mp4");
    fs::write(&movie, []).unwrap();
    let store = prefs(dir.path());
    let mut queue = Playlist::default();
    queue.replace(vec![movie.clone(); 2]);
    let valid = VideoSettings {
        turns: 3,
        ..Default::default()
    };
    queue.pictures.insert(0, valid);
    for (pointer, value) in [
        ("/zoom/percent", 0u32),
        ("/zoom/center/0", 500_001),
        ("/selection/margins/1/1", u32::MAX),
        ("/turns", 4),
        ("/color/hue", 181),
    ] {
        let mut invalid = serde_json::to_value(valid).unwrap();
        *invalid.pointer_mut(pointer).unwrap() = value.into();
        queue
            .pictures
            .insert(1, serde_json::from_value(invalid).unwrap());
        store.set(KEY, &queue).unwrap();
        let restored = load(&store).unwrap().unwrap();
        assert_eq!(restored.files.len(), 2);
        assert!(restored.current_picture() == valid);
        assert!(!restored.pictures.contains_key(&1), "{pointer}");
    }
}

#[test]
#[ignore = "tools/test-video.sh generates a seekable long clip"]
fn playlist_bulk_edit_preserves_decoder_and_pause() {
    let movie = PathBuf::from(std::env::var_os("PLICO_TEST_RESTART").unwrap());
    let mut view = PlayerView::default();
    view.list.replace(vec![movie.clone(); 5]);
    view.list.choose(2);
    let at = Duration::from_secs(5);
    view.open(movie, Some((at, false)));
    await_frame(&mut view, at);
    let epoch = view.input_epoch;
    view.list.selection = Some([0, 4].into());
    view.apply(Action::Bulk(Bulk::Top));
    assert_eq!(view.list.current, 3);
    view.list.selection = Some([0, 1].into());
    view.apply(Action::Bulk(Bulk::Remove));
    assert_eq!(view.list.current, 1);
    assert_eq!(view.input_epoch, epoch);
    await_frame(&mut view, at);
    view.list.selection = Some([1].into());
    view.apply(Action::Bulk(Bulk::Remove));
    assert_eq!(view.list.current, 1);
    assert_ne!(view.input_epoch, epoch);
    await_frame(&mut view, Duration::ZERO);
    view.list.selection = Some([0, 1].into());
    view.apply(Action::Bulk(Bulk::Remove));
    assert!(view.path.is_none() && view.playback.is_none() && view.list.files.is_empty());
}

#[test]
#[ignore = "tools/test-video.sh generates a seekable long clip"]
fn playlist_picture_export_and_append() {
    let movie = PathBuf::from(std::env::var_os("PLICO_TEST_RESTART").unwrap());
    let dir = tempfile::tempdir().unwrap();
    let list = dir.path().join("clips.m3u8");
    let mut view = PlayerView::default();
    view.list.replace(vec![movie.clone(); 2]);
    view.open(movie.clone(), Some((Duration::ZERO, false)));
    await_frame(&mut view, Duration::ZERO);
    let mut picture = crate::playback::VideoSettings {
        turns: 1,
        flip: true,
        ..Default::default()
    }
    .select_region([[0.1, 0.1], [0.9, 0.9]])
    .unwrap();
    picture.zoom = picture.zoom.resized(150, [0.2, -0.15]);
    picture.color.saturation = -30;
    view.apply(Action::Tool(VideoTool::VideoSettings(picture)));
    crate::view::tests::wait(&mut view, &mut |s| s.geometry == picture);
    view.poll_updates();
    let size = view
        .playback
        .as_ref()
        .unwrap()
        .snapshot()
        .frame
        .unwrap()
        .dimensions();
    assert!(size[0] < size[1]);
    files::save(&list, &view.list.snapshot()).unwrap();
    drop(view);
    let mut imported = PlayerView::default();
    imported.install_files(files::expand(vec![list.clone()]).unwrap(), false);
    crate::view::tests::wait(&mut imported, &mut |s| s.frame.is_some());
    let first = imported.playback.as_ref().unwrap().snapshot();
    assert_eq!(first.geometry, picture);
    assert_eq!(first.frame.unwrap().dimensions(), size);
    let epoch = imported.input_epoch;
    imported.install_files(files::expand(vec![list]).unwrap(), true);
    assert_eq!(imported.input_epoch, epoch);
    assert_eq!(imported.list.pictures, [(0, picture), (2, picture)].into());
    imported.select(3);
    crate::view::tests::wait(&mut imported, &mut |s| s.frame.is_some());
    let plain = imported.playback.as_ref().unwrap().snapshot();
    assert_eq!(plain.geometry, Default::default());
    assert_eq!(plain.frame.unwrap().dimensions(), [320, 180]);
    imported.select(2);
    crate::view::tests::wait(&mut imported, &mut |s| s.frame.is_some());
    assert_eq!(
        imported.playback.as_ref().unwrap().snapshot().geometry,
        picture
    );
    imported.apply(Action::Tool(VideoTool::VideoSettings(Default::default())));
    crate::view::tests::wait(&mut imported, &mut |s| s.geometry == Default::default());
    imported.poll_updates();
    let reset = dir.path().join("reset.m3u");
    files::save(&reset, &imported.list.snapshot()).unwrap();
    assert_eq!(
        files::expand(vec![reset]).unwrap().pictures,
        [(0, picture)].into()
    );
}

#[test]
#[ignore = "tools/test-music.sh supplies two episodes with reordered streams"]
fn queue_languages_m3u_reopens_on_the_first_episode() {
    use crate::language::Language;
    let root = PathBuf::from(std::env::var_os("PLICO_TEST_MUSIC").unwrap());
    let list = root.join("series.m3u8");
    let mut view = PlayerView::default();
    view.list
        .replace(vec![root.join("episode2.mkv"), root.join("episode1.mkv")]);
    view.list.choose(1);
    view.settings.languages.audio = Language::Japanese;
    view.settings.languages.subtitles = Some(Language::Chinese);
    view.settings.languages.secondary = Some(Language::English);
    view.open(root.join("episode1.mkv"), Some((Duration::ZERO, false)));
    await_frame(&mut view, Duration::ZERO);
    let state = view.playback.as_ref().unwrap().snapshot();
    assert_eq!(state.audio, Some(2));
    assert_eq!(state.primary.track, Some(0));
    assert_eq!(state.secondary.track, Some(1));
    view.apply(Action::QueueLanguages(tracks::QueueLanguages::selected(
        &state,
    )));
    files::save(&list, &view.list.snapshot()).unwrap();
    assert_eq!(
        fs::read_to_string(&list)
            .unwrap()
            .matches("#PLICO-LANGUAGES:")
            .count(),
        1
    );
    drop(view);

    let mut reopened = PlayerView::default();
    reopened.settings.languages.audio = Language::English;
    reopened.settings.languages.subtitles = None;
    reopened.install_files(files::expand(vec![list]).unwrap(), false);
    crate::view::tests::wait(&mut reopened, &mut |s| s.frame.is_some());
    let state = reopened.playback.as_ref().unwrap().snapshot();
    assert_eq!(state.audio, Some(1));
    assert_eq!(state.primary.track, Some(1));
    assert_eq!(state.secondary.track, Some(0));
    assert_eq!(reopened.settings.languages.audio, Language::English);
    assert_eq!(reopened.settings.languages.subtitles, None);
}

#[test]
#[ignore = "tools/test-pgs.sh supplies a bilingual VobSub pair"]
fn pgs_subtitles_vobsub_languages_roundtrip() {
    use crate::{language::Language, view::tests::wait};
    let dir = PathBuf::from(std::env::var_os("PLICO_TEST_PGS").unwrap());
    let movie = dir.join("bilingual.mp4");
    let list = dir.join("bilingual.m3u8");
    let mut view = PlayerView::default();
    view.list.replace(vec![movie.clone()]);
    view.settings.languages.subtitles = Some(Language::English);
    view.settings.languages.secondary = Some(Language::Chinese);
    view.open(movie, Some((Duration::from_secs(2), false)));
    await_frame(&mut view, Duration::from_secs(2));
    let s = view.playback.as_ref().unwrap().snapshot();
    assert_eq!(s.primary.track, Some(0));
    assert_eq!(s.secondary.track, Some(1));
    let tracks = &s.tracks.subtitles;
    assert_eq!(tracks.len(), 2);
    assert_eq!(tracks[0].external, tracks[1].external);
    for (i, language, start) in [(0, Language::English, 1), (1, Language::Chinese, 6)] {
        let t = &tracks[i];
        assert_eq!(t.language, Some(language));
        assert_eq!(t.stream, i as i32);
        let cues = crate::ffmpeg::Captions::index(
            t.external.as_deref().unwrap(),
            t.index,
            None,
            &Default::default(),
        )
        .unwrap();
        assert_eq!(cues.len(), 1);
        assert_eq!(cues[0].start, Duration::from_secs(start));
    }
    view.apply(Action::Subtitle(Lane::Secondary, None));
    wait(&mut view, &mut |s| s.secondary.track.is_none());
    view.apply(Action::Subtitle(Lane::Secondary, Some(1)));
    wait(&mut view, &mut |s| {
        s.primary.track == Some(0)
            && s.secondary.track == Some(1)
            && s.primary.styled.is_some()
            && s.secondary.styled.is_none()
    });
    view.playback.as_ref().unwrap().seek(Duration::from_secs(7));
    wait(&mut view, &mut |s| {
        s.primary.styled.is_some() && s.secondary.styled.is_some()
    });
    view.apply(Action::SwapSubtitles);
    wait(&mut view, &mut |s| {
        s.primary.track == Some(1) && s.secondary.track == Some(0)
    });
    view.poll_updates();
    files::save(&list, &view.list.snapshot()).unwrap();
    drop(view);

    let mut next = PlayerView::default();
    next.install_files(files::expand(vec![list]).unwrap(), false);
    wait(&mut next, &mut |s| s.frame.is_some());
    let s = next.playback.as_ref().unwrap().snapshot();
    assert_eq!(s.primary.track, Some(1));
    assert_eq!(s.secondary.track, Some(0));
    next.playback.as_ref().unwrap().seek(Duration::from_secs(2));
    wait(&mut next, &mut |s| {
        s.position >= Duration::from_secs(2)
            && s.position < Duration::from_secs(6)
            && s.primary.styled.is_none()
            && s.secondary.styled.is_some()
    });
}

#[test]
#[ignore = "tools/test-pgs.sh supplies a bilingual VobSub pair"]
fn pgs_subtitles_manual_pair_respects_language_and_occupied_lane() {
    use crate::{language::Language, subtitles::Attachment, view::tests::wait};
    let dir = PathBuf::from(std::env::var_os("PLICO_TEST_PGS").unwrap());
    let movie = dir.join("manual.mp4");
    let idx = dir.join("bilingual.idx");
    let mut view = PlayerView::default();
    view.list.replace(vec![movie.clone()]);
    view.settings.languages.subtitles = Some(Language::Chinese);
    view.list
        .remember_subtitles(vec![Attachment::primary(idx.clone())]);
    view.open(movie, Some((Duration::from_secs(2), false)));
    await_frame(&mut view, Duration::from_secs(2));
    let player = view.playback.as_ref().unwrap();
    assert_eq!(player.snapshot().primary.track, Some(1));
    view.apply(Action::Subtitle(Lane::Primary, Some(0)));
    wait(&mut view, &mut |s| s.primary.track == Some(0));
    view.playback.as_ref().unwrap().attach(Lane::Secondary, idx);
    wait(&mut view, &mut |s| s.secondary.track == Some(1));
    let s = view.playback.as_ref().unwrap().snapshot();
    assert_eq!(s.primary.track, Some(0));
    assert_eq!(s.tracks.subtitles.len(), 2);

    view.poll_updates();
    let list = dir.join("manual.m3u8");
    files::save(&list, &view.list.snapshot()).unwrap();
    drop(view);

    let mut restored = PlayerView::default();
    restored.settings.languages.subtitles = None;
    restored.install_files(files::expand(vec![list]).unwrap(), false);
    wait(&mut restored, &mut |s| s.frame.is_some());
    let s = restored.playback.as_ref().unwrap().snapshot();
    assert_eq!(s.primary.track, Some(0));
    assert_eq!(s.secondary.track, Some(1));
    assert_eq!(s.tracks.subtitles.len(), 2);
}

#[test]
#[ignore = "tools/test-angles.sh supplies the multicamera video"]
fn video_angle_follows_occurrence_and_falls_back_after_short_take() {
    use crate::view::tests::wait;
    let movie = PathBuf::from(std::env::var_os("PLICO_TEST_ANGLES").unwrap());
    let list = movie.with_extension("m3u8");
    let at = Duration::from_secs(4);
    let mut view = PlayerView::default();
    view.settings.hardware_decode = false;
    view.list.replace(vec![movie.clone(), movie.clone()]);
    view.open(movie.clone(), Some((at, false)));
    await_frame(&mut view, at);
    view.apply(Action::VideoTrack(1));
    wait(&mut view, &mut |s| s.tracks.video_index == Some(1));
    view.poll_updates();
    view.apply(Action::Edit(0, Edit::Down));
    view.list.choose(0);
    view.open(movie.clone(), Some((Duration::ZERO, false)));
    await_frame(&mut view, Duration::ZERO);
    assert_eq!(
        view.playback
            .as_ref()
            .unwrap()
            .snapshot()
            .tracks
            .video_index,
        Some(0)
    );
    view.apply(Action::VideoTrack(3));
    wait(&mut view, &mut |s| s.tracks.video_index == Some(3));
    view.poll_updates();
    files::save(&list, &view.list.snapshot()).unwrap();
    drop(view);

    let mut next = PlayerView::default();
    next.settings.hardware_decode = false;
    next.install_files(files::expand(vec![list]).unwrap(), false);
    wait(&mut next, &mut |s| s.frame.is_some());
    assert_eq!(
        next.playback
            .as_ref()
            .unwrap()
            .snapshot()
            .tracks
            .video_index,
        Some(3)
    );
    for (i, expected, width) in [(1, 1, 480), (0, 0, 640)] {
        next.list.choose(i);
        next.open(movie.clone(), Some((at, false)));
        await_frame(&mut next, at);
        let s = next.playback.as_ref().unwrap().snapshot();
        assert_eq!(s.tracks.video_index, Some(expected));
        assert_eq!(s.audio, Some(4));
        let Some(crate::playback::Picture::Bitmap(image)) = s.frame else {
            panic!("missing software picture")
        };
        assert_eq!(image.dimensions()[0], width);
    }
    assert!(matches!(
        next.feedback,
        Some(crate::playback::Feedback::AngleUnavailable)
    ));
    next.open(movie, Some((Duration::ZERO, false)));
    await_frame(&mut next, Duration::ZERO);
    assert_eq!(
        next.playback
            .as_ref()
            .unwrap()
            .snapshot()
            .tracks
            .video_index,
        Some(3)
    );
}

#[test]
#[ignore = "tools/test-music.sh supplies bilingual video and a private audio sink"]
fn queue_languages_recent_restores_manual_tracks_after_restart() {
    use crate::view::tests::wait;
    let dir = tempfile::tempdir().unwrap();
    let open = || PlayerView::default().with_store(prefs(dir.path()));
    let movie = PathBuf::from(std::env::var_os("PLICO_TEST_MUSIC").unwrap()).join("episode1.mkv");
    let sub = dir.path().join("manual.srt");
    fs::write(&sub, "1\n00:00:00,000 --> 00:00:02,000\nTranslated\n").unwrap();
    let mut view = open();
    view.list.replace(vec![movie.clone()]);
    view.open(movie.clone(), Some((Duration::ZERO, false)));
    await_frame(&mut view, Duration::ZERO);
    let playback = view.playback.as_ref().unwrap();
    let second = playback.snapshot().tracks.audio[1].index;
    playback.attach(Lane::Secondary, sub.clone());
    view.apply(Action::Subtitle(Lane::Primary, Some(1)));
    view.apply(Action::Delay(Lane::Primary, Some(300)));
    view.apply(Action::Delay(Lane::Secondary, Some(-100)));
    view.apply(Action::Audio(Some(second)));
    view.apply(Action::AudioDelay(Some(150)));
    let matches = |s: &Snapshot| {
        s.audio == Some(second)
            && s.audio_delay_ms == 150
            && s.primary.track == Some(1)
            && s.primary.timing.delay_ms == 300
            && s.secondary.timing.delay_ms == -100
            && s.secondary.caption.as_deref() == Some("Translated")
    };
    wait(&mut view, &mut |s| matches(s));
    view.poll_updates();
    assert!(view.history.choices(&movie).is_some());
    drop(view);
    let mut view = open();
    assert!(!view.settings.restore_playlist);
    view.apply(Action::OpenRecent(movie.clone()));
    wait(&mut view, &mut |s| s.frame.is_some());
    let s = view.playback.as_ref().unwrap().snapshot();
    assert!(
        matches(&s),
        "{:?} {} {:?} {:?} {:?}",
        s.audio,
        s.audio_delay_ms,
        s.primary.track,
        s.primary.timing,
        s.secondary.caption
    );
    assert_eq!(view.list.current_subtitles()[0].file, sub);
    drop(view);

    fs::remove_file(&sub).unwrap();
    let mut view = open();
    view.settings.languages.secondary = None;
    view.apply(Action::OpenRecent(movie.clone()));
    wait(&mut view, &mut |s| s.frame.is_some());
    let state = view.playback.as_ref().unwrap().snapshot();
    assert_eq!(state.audio, Some(second));
    assert_eq!(state.primary.timing.delay_ms, 300);
    assert!(state.secondary.track.is_none());
    assert_eq!(state.secondary.timing.delay_ms, 0);
    assert!(state.tracks.subtitles.iter().all(|t| t.external.is_none()));

    view.apply(Action::Forget(movie.clone()));
    drop(view);
    assert!(open().history.choices(&movie).is_none());
}

#[test]
#[ignore = "tools/test-video.sh supplies a 12 second seekable clip"]
fn playlist_one_time_start_keeps_settings_and_respects_history_privacy() {
    let movie = PathBuf::from(std::env::var_os("PLICO_TEST_RESTART").unwrap());
    let dir = tempfile::tempdir().unwrap();
    let other = dir.path().join("episode2.mp4");
    fs::copy(&movie, &other).unwrap();
    let at = Duration::from_millis(5250);
    for automatic in [false, true] {
        let mut view = PlayerView::default().with_store(prefs(dir.path()));
        view.settings.resume = automatic;
        view.list.replace(vec![movie.clone(), other.clone()]);
        view.list.choose(1);
        view.open(other.clone(), Some((at, false)));
        await_frame(&mut view, at);
        view.history
            .remember(&movie, at, Duration::from_secs(12), false);
        view.history
            .remember(&other, at, Duration::from_secs(12), false);
        view.apply(Action::Forget(other.clone()));
        let expected = if automatic { Duration::ZERO } else { at };
        view.apply(Action::SelectAt(0, expected));
        crate::view::tests::wait(&mut view, &mut |s| {
            s.state == State::Playing && s.frame.is_some()
        });
        let now = view.playback.as_ref().unwrap().snapshot().position;
        assert!(
            now >= expected && now < expected + Duration::from_secs(2),
            "{now:?}"
        );
        assert_eq!(view.settings.resume, automatic);
        assert_eq!(view.list.current, 0);
        view.stop();
        assert!(!view.history.entries().iter().any(|entry| entry.0 == other));
        assert_eq!(view.history.resume_point(&movie).is_zero(), automatic);
    }
}

#[test]
#[ignore = "tools/test-video.sh supplies a 12 second seekable clip"]
fn playlist_pause_on_open_preserves_resume_and_keeps_queue_actions_independent() {
    let movie = PathBuf::from(std::env::var_os("PLICO_TEST_RESTART").unwrap());
    let dir = tempfile::tempdir().unwrap();
    let other = dir.path().join("second.mp4");
    fs::copy(&movie, &other).unwrap();
    let at = Duration::from_secs(5);
    let mut view = PlayerView::with_files(vec![movie.clone()]).with_store(prefs(dir.path()));
    view.settings.pause_on_open = true;
    view.history
        .remember(&movie, at, Duration::from_secs(12), false);
    view.set_gpu_context(None);
    assert!(!view.playback.as_ref().unwrap().snapshot().wants_playback);
    await_frame(&mut view, at);
    let epoch = view.input_epoch;
    view.apply(Action::Append(vec![other.clone()]));
    assert_eq!(view.input_epoch, epoch);
    await_frame(&mut view, at);
    view.apply(Action::Skip(true));
    crate::view::tests::wait(&mut view, &mut |s| {
        s.state == State::Playing && s.frame.is_some()
    });
    assert_eq!(view.path.as_ref(), Some(&other));
    view.apply(Action::OpenRecent(movie.clone()));
    await_frame(&mut view, at);
    view.settings.resume = false;
    view.apply(Action::Open(vec![movie, other]));
    await_frame(&mut view, Duration::ZERO);
    view.advance_playlist(true);
    crate::view::tests::wait(&mut view, &mut |s| {
        s.state == State::Playing && s.frame.is_some()
    });
    assert_eq!(view.list.current, 1);
}
