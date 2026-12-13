use super::*;
use std::time::Instant;

fn wait(view: &mut PlayerView, ready: impl Fn(&Snapshot) -> bool) -> Snapshot {
    let start = Instant::now();
    loop {
        view.poll_updates();
        let s = view.playback.as_ref().unwrap().snapshot();
        assert_ne!(s.state, State::Failed, "{:?}", s.error);
        if s.frame.is_some() && ready(&s) {
            return s;
        }
        assert!(
            start.elapsed() < Duration::from_secs(8),
            "track {:?}, {:?}, {:?}, {:?}",
            s.tracks.video_index,
            s.state,
            s.position,
            s.error
        );
        std::thread::park_timeout(Duration::from_millis(2));
    }
}

#[test]
#[ignore = "run tools/test-angles.sh with a private audio sink"]
fn video_angle_preserves_transport_and_rolls_back_unavailable_picture() {
    let file = PathBuf::from(std::env::var_os("PLICO_TEST_ANGLES").unwrap());
    #[cfg(target_os = "linux")]
    let gpu = std::env::var_os("PLICO_TEST_GPU").map(|_| crate::gpu::tests::renderer());
    let mut view = PlayerView::default();
    #[cfg(target_os = "linux")]
    if let Some(renderer) = &gpu {
        let thread = std::thread::current();
        view.gpu = Some(renderer.external_gpu_context());
        view.wake = Some(std::sync::Arc::new(move || thread.unpark()));
    }
    let at = Duration::from_secs(4);
    view.settings.hardware_decode = false;
    view.open(file, Some((at, false)));
    let initial = wait(&mut view, |s| {
        s.state == State::Paused && s.primary.caption.is_some()
    });
    assert!(matches!(initial.frame, Some(Picture::Bitmap(_))));
    assert_eq!(initial.tracks.videos.len(), 4);
    assert_eq!(initial.audio, Some(4));
    assert_eq!(initial.tracks.video_index, Some(0));
    #[cfg(target_os = "linux")]
    let test_hardware = gpu.is_some();
    #[cfg(target_os = "macos")]
    let test_hardware = true;
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if test_hardware {
        for enabled in [true, false, true] {
            view.apply(Action::Settings(settings::Settings {
                hardware_decode: enabled,
                ..view.settings
            }));
            let state = wait(&mut view, |s| {
                #[cfg(target_os = "macos")]
                {
                    s.videotoolbox == enabled
                }
                #[cfg(target_os = "linux")]
                {
                    matches!(s.frame, Some(Picture::External(_))) == enabled
                }
            });
            assert_eq!(state.state, State::Paused);
            assert_eq!(state.position, at);
            assert_eq!(state.audio, initial.audio);
            assert_eq!(state.primary.caption.as_deref(), Some("All cameras"));
        }
    }
    for (index, w) in [(1, 480), (2, 320), (0, 640), (3, 640)] {
        view.apply(Action::VideoTrack(index));
        let state = wait(&mut view, |s| {
            if index == 3 {
                s.error.is_some()
            } else {
                s.tracks.video_index == Some(index)
            }
        });
        let active = if index == 3 { 0 } else { index };
        assert_eq!(state.tracks.video_index, Some(active));
        assert_eq!(state.state, State::Paused);
        assert_eq!(state.position, at);
        assert_eq!(state.audio, initial.audio);
        assert_eq!(state.primary.caption.as_deref(), Some("All cameras"));
        #[cfg(target_os = "macos")]
        assert_eq!(state.videotoolbox, active != 2);
        let picture = state.frame.unwrap();
        #[cfg(target_os = "linux")]
        assert_eq!(
            matches!(picture, Picture::External(_)),
            gpu.is_some() && active != 2
        );
        let image = match picture {
            Picture::Bitmap(b) => b,
            #[cfg(target_os = "linux")]
            Picture::External(frame) => {
                crate::gpu::capture(view.gpu.as_ref().unwrap(), &frame).unwrap()
            }
        };
        assert_eq!(image.dimensions()[0], w);
        let center = image.pixels().len() / 2 + w as usize * 2;
        let rgb = &image.pixels()[center..center + 3];
        assert!(
            rgb[active as usize] > 200 && rgb[(active as usize + 1) % 3] < 50,
            "{rgb:?}"
        );
    }
    view.apply(Action::Toggle);
    wait(&mut view, |s| s.state == State::Playing && s.position > at);
    view.apply(Action::VideoTrack(1));
    wait(&mut view, |s| {
        s.tracks.video_index == Some(1)
            && s.state == State::Playing
            && s.position > at + Duration::from_millis(300)
    });

    #[cfg(target_os = "linux")]
    if gpu.is_some() {
        let before = view.playback.as_ref().unwrap().snapshot();
        assert!(matches!(before.frame, Some(Picture::External(_))));
        view.apply(Action::Settings(settings::Settings {
            hardware_decode: false,
            ..view.settings
        }));
        let after = wait(&mut view, |s| {
            matches!(s.frame, Some(Picture::Bitmap(_))) && s.position > before.position
        });
        assert_eq!(after.state, State::Playing);
        assert_eq!(after.tracks.video_index, Some(1));
        assert_eq!(after.audio, initial.audio);
        assert_eq!(after.primary.caption.as_deref(), Some("All cameras"));
    }
}
