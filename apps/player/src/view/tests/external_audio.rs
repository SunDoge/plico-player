use super::*;

fn wait(view: &mut PlayerView, ready: impl Fn(&Snapshot) -> bool) -> Snapshot {
    let start = std::time::Instant::now();
    loop {
        view.poll_updates();
        let s = view.playback.as_ref().unwrap().snapshot();
        if ready(&s) {
            return s;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "{:?} at {:?}, track {:?}, error {:?}",
            s.state,
            s.position,
            s.audio,
            s.error
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn attach(view: &mut PlayerView, path: PathBuf) {
    assert!(view.on_unhandled_key(
        &KeyEvent::logical(
            plico::KeyPhase::Down,
            "a",
            Modifiers::CONTROL | Modifiers::SHIFT
        ),
        Duration::ZERO
    ));
    let request = view.take_effect().unwrap();
    assert!(matches!(&request.payload, EffectPayload::DialogOpen(d) if !d.multiple));
    view.complete_effect(EffectCompletion {
        id: request.id,
        op: request.payload.op(),
        result: EffectResult::DialogPaths(Some(vec![path.to_string_lossy().into_owned()])),
    });
}

#[test]
fn stale_track_picker_cannot_target_the_next_video() {
    let mut view = PlayerView::default();
    for picker in [
        Picker::Audio,
        Picker::Subtitle(Lane::Primary),
        Picker::Subtitle(Lane::Secondary),
    ] {
        view.choose_file(picker);
        let request = view.take_effect().unwrap();
        view.stop();
        assert!(view.chooser.is_none());
        view.choose_file(Picker::Open);
        view.take_effect().unwrap();
        view.complete_effect(EffectCompletion {
            id: request.id,
            op: request.payload.op(),
            result: EffectResult::DialogPaths(None),
        });
        assert!(matches!(view.chooser, Some((_, Picker::Open))));
        view.chooser = None;
    }
}

#[test]
#[ignore = "run tools/test-music.sh with a private audio sink and Vulkan"]
fn external_audio_switch_and_seek() {
    let dir = PathBuf::from(std::env::var_os("PLICO_TEST_MUSIC").unwrap());
    let mut view = PlayerView::default();
    let at = Duration::from_secs(1);
    view.open(dir.join("sync.mkv"), Some((at, false)));
    let initial = wait(&mut view, |s| s.state == State::Paused && s.frame.is_some());
    assert_eq!(initial.tracks.audio.len(), 2);
    assert!(initial.audio.is_some());

    attach(&mut view, dir.join("english-first.mka"));
    let loaded = wait(&mut view, |s| s.tracks.audio.len() == 4);
    assert_eq!(loaded.position, at);
    assert_eq!(loaded.state, State::Paused);
    let first = loaded.tracks.audio[2].index;
    let second = loaded.tracks.audio[3].index;
    assert!(first < 0 && second < 0 && first != second);
    assert_eq!(loaded.audio, Some(first));
    assert!(loaded.tracks.audio[3].label.contains("english-first.mka"));
    assert!(view.on_unhandled_key(
        &KeyEvent::logical(plico::KeyPhase::Down, "a", Modifiers::empty()),
        Duration::ZERO
    ));
    view.apply(Action::AudioDelay(Some(50)));
    view.apply(Action::Speed(Speed::DOUBLE));
    let target = Duration::from_millis(1500);
    view.apply(Action::Seek {
        position: target,
        now: Duration::ZERO,
    });
    wait(&mut view, |s| {
        s.audio == Some(second) && s.position == target && s.speed == Speed::DOUBLE
    });
    attach(&mut view, dir.join("clip.mp4"));
    let rejected = wait(&mut view, |s| s.error.is_some());
    assert_eq!(rejected.audio, Some(second));
    assert_eq!(rejected.tracks.audio.len(), 4);
    attach(&mut view, dir.join("english-first.mka"));
    let again = wait(&mut view, |s| s.audio == Some(first) && s.error.is_none());
    assert_eq!(again.tracks.audio.len(), 4);
    view.apply(Action::Audio(initial.audio));
    let original = wait(&mut view, |s| s.audio == initial.audio);
    assert_eq!(original.position, target);
    assert_eq!(original.audio_delay_ms, 50);
    assert_eq!(original.state, State::Paused);

    view.open(dir.join("clip.mp4"), Some((Duration::ZERO, false)));
    let silent = wait(&mut view, |s| s.state == State::Paused && s.frame.is_some());
    assert!(silent.tracks.audio.is_empty());
    attach(&mut view, dir.join("short.wav"));
    wait(&mut view, Snapshot::can_sync_audio);
    view.apply(Action::Toggle);
    let ended = wait(&mut view, |s| s.state == State::Ended);
    assert!(ended.error.is_none());
    assert_eq!(ended.position, Duration::from_secs(2));
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "run tools/test-music.sh with a private audio sink and Vulkan"]
fn switch_output_device() {
    let dir = PathBuf::from(std::env::var_os("PLICO_TEST_MUSIC").unwrap());
    use plico_platform::{app_dirs::AppDirectories, preferences::Preferences};
    let root = tempfile::tempdir().unwrap();
    let dirs = AppDirectories::isolated(root.path(), root.path());
    let launch = || PlayerView::default().with_store(Preferences::new(&dirs));
    let mut view = launch();
    let at = Duration::from_millis(1200);
    view.open(dir.join("sync.mkv"), Some((at, false)));
    let initial = wait(&mut view, |s| s.state == State::Paused && s.frame.is_some());
    let devices = crate::audio::output_devices().unwrap();
    let capture = devices
        .iter()
        .find(|(id, _)| id.id() == "plico_capture")
        .unwrap_or_else(|| panic!("no capture device in {devices:?}"))
        .0
        .clone();
    let missing = std::sync::Arc::new(cpal::DeviceId::new(capture.host(), "plico_missing"));
    view.apply(Action::Output(Some(missing.clone())));
    let invalid = wait(&mut view, |s| s.error.is_some());
    assert!(invalid.output.is_none());
    assert_eq!(invalid.audio, initial.audio);
    view.apply(Action::Output(Some(capture.clone())));
    let switched = wait(&mut view, |s| s.output.as_ref() == Some(&capture));
    assert!(switched.error.is_none());
    assert!(launch().output.is_none());
    view.apply(Action::StartupOutput(switched.output.clone()));
    assert_eq!(switched.position, at);
    assert_eq!(switched.state, State::Paused);
    view.apply(Action::Toggle);
    let playing = wait(&mut view, |s| s.position > at + Duration::from_millis(280));
    view.apply(Action::Output(None));
    let back = wait(&mut view, |s| s.output.is_none());
    assert_eq!(back.state, State::Playing);
    assert!(back.position >= playing.position);
    assert_eq!(back.audio, initial.audio);
    wait(&mut view, |s| s.position > back.position);
    let pcm = std::fs::read(dir.join("output.raw")).unwrap();
    assert!(
        pcm.iter().filter(|&&b| b != 0).count() > 1024,
        "silent capture: {} bytes",
        pcm.len()
    );

    drop(view);
    let mut view = launch();
    assert_eq!(view.output.as_ref(), Some(&capture));
    view.open(dir.join("plain.flac"), Some((at, false)));
    let restored = wait(&mut view, |s| s.state == State::Paused);
    assert_eq!(restored.output.as_ref(), Some(&capture));
    assert!(!restored.disconnected);
    // Simulate an endpoint that disappeared while the app was closed.
    view.apply(Action::StartupOutput(Some(missing)));
    drop(view);
    let mut view = launch();
    view.open(
        dir.join("plain.flac"),
        Some((Duration::from_millis(500), true)),
    );
    let lost = wait(&mut view, |s| s.disconnected && s.state == State::Paused);
    assert!(lost.music() && lost.error.is_some());
    assert_eq!(lost.position, Duration::from_millis(500));
    view.apply(Action::Output(None));
    let recovered = wait(&mut view, |s| !s.disconnected && s.output.is_none());
    assert_eq!(recovered.position, lost.position);
    assert_eq!(recovered.state, State::Paused);
    assert!(recovered.error.is_none());
    assert_eq!(launch().output, lost.output);
    view.apply(Action::StartupOutput(None));
    assert!(launch().output.is_none());
    view.apply(Action::Toggle);
    wait(&mut view, |s| {
        s.position > lost.position && s.state == State::Playing
    });
}

fn wait_queue(view: &mut PlayerView) {
    let start = std::time::Instant::now();
    while view.queue_task.is_some() {
        view.poll_updates();
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
#[ignore = "run tools/test-music.sh with a private audio sink and Vulkan"]
fn external_audio_playlist_roundtrip() {
    let dir = PathBuf::from(std::env::var_os("PLICO_TEST_MUSIC").unwrap());
    let file = dir.join("sync.mkv");
    let mut view = PlayerView::default();
    view.list.append(vec![file.clone(), file.clone()]);
    view.open(file, Some((Duration::from_secs(1), false)));
    wait(&mut view, |s| s.state == State::Paused && s.frame.is_some());
    attach(&mut view, dir.join("english-first.mka"));
    let loaded = wait(&mut view, |s| s.tracks.audio.len() == 4);
    let second = loaded.tracks.audio[3].index;
    view.apply(Action::Audio(Some(second)));
    view.apply(Action::AudioDelay(Some(150)));
    wait(&mut view, |s| {
        s.audio == Some(second) && s.audio_delay_ms == 150
    });
    view.poll_updates();
    view.apply(Action::Edit(0, playlist::Edit::Down));
    assert_eq!(view.list.current, 1);
    view.select(0);
    let plain = wait(&mut view, |s| s.frame.is_some());
    assert_eq!(plain.tracks.audio.len(), 2);
    assert_eq!(plain.audio_delay_ms, 0);
    fn check_track(view: &mut PlayerView) {
        view.select(1);
        let s = wait(view, |s| s.frame.is_some());
        assert_eq!(s.tracks.audio.len(), 4, "{:?}", s.error);
        assert_eq!(s.audio, Some(s.tracks.audio[3].index));
        assert_eq!(s.audio_delay_ms, 150);
    }
    check_track(&mut view);
    let path = dir.join("ext-test.m3u8");
    view.choose_file(Picker::SaveList);
    let req = view.take_effect().unwrap();
    view.complete_effect(EffectCompletion {
        id: req.id,
        op: req.payload.op(),
        result: EffectResult::DialogPaths(Some(vec![path.display().to_string()])),
    });
    wait_queue(&mut view);
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(saved.contains("#PLICO-AUDIO:"));
    assert!(!saved.contains(dir.to_str().unwrap()));
    drop(view);
    let mut fresh = PlayerView::default();
    fresh.apply(Action::Open(vec![path]));
    wait_queue(&mut fresh);
    check_track(&mut fresh);
    fresh.apply(Action::Audio(None));
    wait(&mut fresh, |s| s.audio.is_none());
    fresh.poll_updates();
    fresh.select(0);
    wait(&mut fresh, |s| s.frame.is_some());
    fresh.select(1);
    let s = wait(&mut fresh, |s| s.frame.is_some());
    assert!(s.audio.is_none());
    assert_eq!(s.audio_delay_ms, 150);
}

#[test]
#[ignore = "tools/test-music.sh supplies remuxed bilingual tracks and a private sink"]
fn external_audio_remux_matches_language_and_drops_unrelated_delay() {
    use crate::{language::Language, playback::Retry};
    let dir = PathBuf::from(std::env::var_os("PLICO_TEST_MUSIC").unwrap());
    let movie = dir.join("sync.mkv");
    let sidecar = dir.join("dub · copy.mka");
    let replace = |name: &str| {
        let staged = dir.join("staged.mka");
        std::fs::copy(dir.join(name), &staged).unwrap();
        std::fs::rename(staged, &sidecar).unwrap();
    };
    replace("english-first.mka");
    let mut view = PlayerView::default();
    view.list.append(vec![movie.clone()]);
    let paused = |s: &Snapshot| s.state == State::Paused && s.frame.is_some();
    let at = Duration::from_millis(500);
    view.open(movie.clone(), Some((at, false)));
    wait(&mut view, paused);
    attach(&mut view, sidecar.clone());
    let loaded = wait(&mut view, |s| s.tracks.audio.len() == 4);
    let id = loaded.tracks.audio[3].index;
    view.apply(Action::Audio(Some(id)));
    view.apply(Action::AudioDelay(Some(150)));
    let first = wait(&mut view, |s| {
        s.audio == Some(id) && s.audio_delay_ms == 150
    });
    view.poll_updates();
    let retry = std::sync::Arc::new(Retry::capture(&first));
    replace("japanese-first.mka");
    for settings in [None, Some(retry.clone())] {
        view.open_session(movie.clone(), Some(at), false, settings);
        let s = wait(&mut view, paused);
        let selected = s
            .tracks
            .audio
            .iter()
            .find(|t| Some(t.index) == s.audio)
            .unwrap();
        assert!(selected.external.is_some());
        assert_eq!(selected.language, Some(Language::Japanese));
        assert_eq!(selected.stream, 0);
        assert_eq!(s.audio_delay_ms, 150);
        assert_eq!(s.position, at);
    }
    replace("plain.flac");
    for settings in [None, Some(retry)] {
        view.open_session(movie.clone(), Some(at), false, settings);
        let s = wait(&mut view, paused);
        assert!(s.audio.is_some_and(|id| id >= 0));
        assert_eq!(s.audio_delay_ms, 0);
        assert_eq!(s.tracks.audio.len(), 3);
        assert!(s.tracks.audio[2].external.is_some());
    }
}
