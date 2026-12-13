use super::*;
use std::time::Instant;

#[test]
#[ignore = "tools/test-pacing.sh supplies 360 frames at 120 Hz"]
fn high_rate_frame_pacing() {
    let file = PathBuf::from(std::env::var_os("PLICO_TEST_PACING").unwrap());
    #[cfg(target_os = "linux")]
    let gpu = std::env::var_os("PLICO_TEST_GPU").map(|_| crate::gpu::tests::renderer());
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
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::park_timeout(Duration::from_millis(2));
        }
        let start = Instant::now();
        view.playback.as_ref().unwrap().toggle();
        let mut stalled = false;
        let mut catch_up = None;
        let mut observed = 0;
        let mut delays = Vec::new();
        loop {
            let s = sample(&mut view);
            assert_ne!(s.state, State::Failed, "{:?}", s.error);
            let stats = s.video_stats;
            if stats.rendered != observed {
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
                    "pacing hardware={hardware} stall={stall} speed={} rendered={} skipped={} elapsed_ms={} p50_us={} p95_us={} samples={}",
                    speed.label(),
                    stats.rendered,
                    stats.skipped,
                    start.elapsed().as_millis(),
                    delays[delays.len() / 2],
                    delays[delays.len() * 95 / 100],
                    delays.len()
                );
                assert_eq!(stats.rendered + stats.skipped, 360);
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
