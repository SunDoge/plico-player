use super::*;
use std::time::Instant;

#[test]
#[ignore = "tools/test-pacing.sh supplies 360 frames at 120 Hz"]
fn high_rate_frame_pacing() {
    check_pacing(360, true, false);
}

#[test]
#[ignore = "tools/test-music.sh supplies 75 interlaced frames and private audio"]
fn interlaced_audio_pacing() {
    check_pacing(150, false, false);
    check_pacing(150, false, true);
}

fn check_pacing(expected: u64, progressive: bool, adaptive_fields: bool) {
    let file = PathBuf::from(std::env::var_os("PLICO_TEST_PACING").unwrap());
    #[cfg(target_os = "linux")]
    let gpu = std::env::var_os("PLICO_TEST_GPU")
        .filter(|_| progressive)
        .map(|_| crate::gpu::tests::renderer());
    #[cfg(target_os = "linux")]
    let hardware = gpu.is_some();
    #[cfg(not(target_os = "linux"))]
    let hardware = false;
    for (speed, stall) in [
        (Speed::NORMAL, false),
        (Speed::DOUBLE, false),
        (Speed::NORMAL, true),
    ] {
        if stall && !hardware {
            continue;
        }
        let mut view = PlayerView::default();
        view.settings.speed = speed;
        #[cfg(target_os = "linux")]
        if let Some(renderer) = &gpu {
            let thread = std::thread::current();
            view.gpu = Some(renderer.external_gpu_context());
            view.wake = Some(std::sync::Arc::new(move || thread.unpark()));
        }
        view.open(file.clone(), Some((Duration::ZERO, false)));
        let sample = |view: &mut PlayerView| {
            if hardware {
                view.poll_updates();
            }
            view.playback.as_ref().unwrap().snapshot()
        };
        let start = Instant::now();
        loop {
            let s = sample(&mut view);
            assert_ne!(s.state, State::Failed, "{:?}", s.error);
            if s.state == State::Paused && s.frame.is_some() {
                #[cfg(target_os = "linux")]
                assert_eq!(matches!(s.frame, Some(Picture::External(_))), hardware);
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "no initial picture at {} state={:?} position={:?} error={:?}",
                speed.label(),
                s.state,
                s.position,
                s.error
            );
            std::thread::park_timeout(Duration::from_millis(2));
        }
        if adaptive_fields {
            view.apply(Action::Tool(VideoTool::VideoSettings(
                crate::playback::VideoSettings {
                    adaptive_fields: true,
                    ..Default::default()
                },
            )));
            wait(&mut view, &mut |s| {
                s.geometry.adaptive_fields && s.state == State::Paused
            });
        }
        let start = Instant::now();
        view.playback.as_ref().unwrap().toggle();
        let mut stalled = false;
        let mut catch_up = None;
        let mut observed = 0;
        let mut skipped = 0;
        let mut last_picture = start;
        let mut delays = Vec::new();
        loop {
            let s = sample(&mut view);
            assert_ne!(s.state, State::Failed, "{:?}", s.error);
            let stats = s.video_stats;
            if stats.rendered != observed {
                if stats.skipped > skipped {
                    eprintln!(
                        "catch-up after frame {observed}: skipped={} wall_gap_us={} position_ms={}",
                        stats.skipped - skipped,
                        last_picture.elapsed().as_micros(),
                        s.position.as_millis()
                    );
                    skipped = stats.skipped;
                }
                last_picture = Instant::now();
                observed = stats.rendered;
                delays.push(stats.lateness.as_micros());
                if stalled && stats.skipped > 0 && catch_up.is_none() {
                    catch_up = Some(stats.lateness);
                }
            }
            if stall && !stalled && s.position >= Duration::from_secs(1) {
                // Stop servicing Vulkan requests, then require the worker to catch up.
                std::thread::sleep(Duration::from_millis(250));
                stalled = true;
            }
            if s.state == State::Ended {
                delays.sort_unstable();
                eprintln!(
                    "pacing hardware={hardware} adaptive={adaptive_fields} stall={stall} speed={} rendered={} skipped={} elapsed_ms={} p50_us={} p95_us={} samples={}",
                    speed.label(),
                    stats.rendered,
                    stats.skipped,
                    start.elapsed().as_millis(),
                    delays[delays.len() / 2],
                    delays[delays.len() * 95 / 100],
                    delays.len()
                );
                assert_eq!(stats.rendered + stats.skipped, expected);
                if !progressive {
                    let duration = Duration::from_secs(3).div_f64(speed.factor());
                    assert!(start.elapsed().abs_diff(duration) < Duration::from_millis(500));
                    assert!(stats.rendered > expected / 2);
                }
                assert!(stats.rendered > 1);
                if stall {
                    assert!(stalled && stats.skipped > 0);
                    eprintln!("first post-skip delay: {catch_up:?}");
                    assert!(catch_up.is_some_and(|d| d < Duration::from_millis(17)));
                    assert!(stats.lateness < Duration::from_millis(30));
                }
                if std::env::var_os("PLICO_TEST_AUDIO_CLOCK").is_some() {
                    assert!(s.audio.is_some() && !s.disconnected, "{:?}", s.error);
                }
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::park_timeout(Duration::from_micros(750));
        }
    }
}

#[test]
#[ignore = "tools/test-fields.sh supplies MPEG-2 with alternating scanlines"]
fn deinterlace_fields_cadence() {
    let root = PathBuf::from(std::env::var_os("PLICO_TEST_FIELDS").unwrap());
    for (file, count) in [("progressive", 6), ("tff", 12), ("bff", 12), ("ntsc", 60)] {
        let mut view = PlayerView::default();
        view.open(
            root.join(format!("{file}.mkv")),
            Some((Duration::ZERO, false)),
        );
        wait(&mut view, &mut |s| {
            s.state == State::Paused && s.frame.is_some()
        });
        let p = view.playback.as_ref().unwrap();
        let start = Instant::now();
        p.toggle();
        loop {
            let state = p.snapshot();
            assert_ne!(state.state, State::Failed, "{:?}", state.error);
            if state.state == State::Ended {
                let stats = state.video_stats;
                eprintln!(
                    "{file} rendered={} skipped={} elapsed={:?}",
                    stats.rendered,
                    stats.skipped,
                    start.elapsed()
                );
                assert_eq!(stats.rendered + stats.skipped, count);
                assert!(stats.rendered > count / 2);
                let duration = state.duration.unwrap();
                assert!(start.elapsed() >= duration.saturating_sub(Duration::from_millis(50)));
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

#[test]
#[ignore = "tools/test-fields.sh supplies two field orders"]
fn deinterlace_fields_step_and_seek() {
    let root = PathBuf::from(std::env::var_os("PLICO_TEST_FIELDS").unwrap());
    for (name, first_light) in [("tff", false), ("bff", true)] {
        let mut view = PlayerView::default();
        view.open(
            root.join(format!("{name}.mkv")),
            Some((Duration::ZERO, false)),
        );
        let check = |view: &mut PlayerView, ms: u64| {
            let light = first_light ^ (ms % 40 >= 20);
            wait(view, &mut |s| {
                s.state == State::Paused
                    && s.position == Duration::from_millis(ms)
                    && matches!(&s.frame,Some(Picture::Bitmap(image)) if (image.pixels()[(320*100+160)*4]>128) == light)
            });
        };
        check(&mut view, 0);
        for (forward, ms) in [
            (true, 20),
            (true, 40),
            (false, 20),
            (false, 0),
            (true, 20),
            (true, 40),
        ] {
            view.playback
                .as_ref()
                .unwrap()
                .tool(VideoTool::Frame(forward));
            check(&mut view, ms);
        }
        for ms in [61, 20, 19, 80] {
            view.playback
                .as_ref()
                .unwrap()
                .seek(Duration::from_millis(ms));
            check(&mut view, ms);
        }
    }
}

#[test]
#[ignore = "tools/test-video.sh supplies sparse Matroska timestamps"]
fn variable_frame_seek_and_step() {
    let movie = PathBuf::from(std::env::var_os("PLICO_TEST_VFR").unwrap());
    let ms = Duration::from_millis;
    #[cfg(target_os = "linux")]
    let gpu = std::env::var_os("PLICO_TEST_GPU").map(|_| crate::gpu::tests::renderer());
    #[cfg(target_os = "linux")]
    let hardware = gpu.is_some();
    #[cfg(not(target_os = "linux"))]
    let hardware = false;
    for use_gpu in [false, true].into_iter().take(1 + usize::from(hardware)) {
        let mut view = PlayerView::default();
        #[cfg(target_os = "linux")]
        if use_gpu {
            view.gpu = Some(gpu.as_ref().unwrap().external_gpu_context());
            view.wake = Some(std::sync::Arc::new(|| {}));
        }
        let check = |view: &mut PlayerView, at: u64, light: bool| {
            wait(view, &mut |s| {
                s.frame.is_some() && s.state == State::Paused && s.position == ms(at)
            });
            let state = view.playback.as_ref().unwrap().snapshot();
            let image = match state.frame.unwrap() {
                Picture::Bitmap(image) => {
                    assert!(!use_gpu);
                    image
                }
                #[cfg(target_os = "linux")]
                Picture::External(surface) => {
                    assert!(use_gpu);
                    crate::gpu::capture(&gpu.as_ref().unwrap().external_gpu_context(), &surface)
                        .unwrap()
                }
            };
            assert_eq!(
                image.pixels()[(320 * 90 + 160) * 4] > 128,
                light,
                "at {at} ms"
            );
        };
        view.open(movie.clone(), Some((ms(450), false)));
        check(&mut view, 450, true);
        for (forward, at, light) in [
            (true, 700, false),
            (false, 100, true),
            (false, 0, false),
            (true, 100, true),
            (true, 700, false),
            (true, 900, false),
            (false, 700, false),
        ] {
            view.apply(Action::Tool(VideoTool::Frame(forward)));
            check(&mut view, at, light);
        }
    }
}
