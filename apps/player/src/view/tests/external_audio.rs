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
    let mut view = PlayerView::default();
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

    // A previously selected device disappeared between playlist items.
    view.stop();
    view.output = Some(missing);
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
    view.apply(Action::Toggle);
    wait(&mut view, |s| {
        s.position > lost.position && s.state == State::Playing
    });
}
