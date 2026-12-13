use super::*;
use crate::playback::{Playback, Start, State};

fn color(layer: &Layer, rgb: [u8; 3]) -> Option<&Run> {
    layer.runs.iter().find(|run| {
        run.bitmap
            .pixels()
            .as_chunks::<4>()
            .0
            .iter()
            .any(|p| p[..3] == rgb && p[3] >= 200)
    })
}

#[test]
#[ignore = "run tools/test-ass.sh with FFmpeg, libass and a Vulkan renderer"]
fn styled_subtitles() {
    let root = std::path::PathBuf::from(std::env::var_os("PLICO_TEST_ASS").unwrap());
    for (file, index) in [("styled.ass", -1), ("embedded.mkv", 1)] {
        let path = std::ffi::CString::new(root.join(file).as_os_str().as_encoded_bytes()).unwrap();
        let cues = crate::ffmpeg::Captions::index(&path, index, None, &Default::default()).unwrap();
        assert_eq!(
            cues.iter()
                .map(|cue| (cue.start.as_secs(), cue.text.as_ref()))
                .collect::<Vec<_>>(),
            [(0, "North"), (1, "South"), (6, "Moving")]
        );
    }
    for file in ["styled.mp4", "embedded.mkv"] {
        let player = Playback::open(
            &root.join(file),
            Start {
                #[cfg(target_os = "linux")]
                hardware_decode: true,
                attachments: Vec::new(),
                retry: None,
                output: None,
                render_context: Default::default(),
                mix: Default::default(),
                equalizer: Default::default(),
                languages: Default::default(),
                auto_subtitles: true,
                gain: 0.,
                speed: Default::default(),
                position: Duration::from_secs(2),
                paused: true,
            },
            None,
            #[cfg(target_os = "linux")]
            None,
        )
        .unwrap();
        if file == "embedded.mkv" {
            player.subtitle(crate::subtitles::Lane::Primary, Some(0));
        }
        let wait = |ready: &dyn Fn(&crate::playback::Snapshot) -> bool| {
            let start = std::time::Instant::now();
            loop {
                let s = player.snapshot();
                assert_ne!(s.state, State::Failed, "{:?}", s.error);
                if s.state == State::Paused && ready(&s) {
                    return s;
                }
                assert!(
                    start.elapsed() < Duration::from_secs(6),
                    "{file} at {:?}, track {:?}, runs {:?}, error {:?}",
                    s.position,
                    s.primary.track,
                    s.primary.styled.as_ref().map(|l| l.runs.len()),
                    s.error
                );
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        let yellow = [255, 255, 0];
        let cyan = [0, 255, 255];
        let red = [255, 0, 0];
        let both = |s: &crate::playback::Snapshot| {
            s.primary
                .styled
                .as_ref()
                .is_some_and(|l| color(l, yellow).is_some() && color(l, cyan).is_some())
        };
        let first = wait(&both).primary.styled.unwrap();
        assert_eq!(first.size, [1920, 1080]);
        assert!(color(&first, yellow).unwrap().offset[1] < 180);
        assert!(color(&first, cyan).unwrap().offset[1] > 810);
        assert!(color(&first, [0, 0, 0]).is_some());
        let width = |l: &Layer| color(l, cyan).unwrap().bitmap.dimensions()[0];
        player.set_caption_style(Style {
            scale: 150,
            lift: 0,
            ..Default::default()
        });
        wait(&|s| both(s) && width(s.primary.styled.as_ref().unwrap()) > width(&first));
        player.adjust_delay(crate::subtitles::Lane::Primary, Some(3000));
        wait(&|s| s.primary.delay_ms == 3000 && s.primary.styled.is_none());
        player.adjust_delay(crate::subtitles::Lane::Primary, None);
        wait(&both);
        for (ms, right) in [(6500, false), (8500, true)] {
            player.seek(Duration::from_millis(ms));
            wait(&|s| {
                s.primary.styled.as_ref().is_some_and(|l| {
                    color(l, red).is_some_and(|run| (run.offset[0] > 960) == right)
                })
            });
        }
        player.seek(Duration::from_secs(2));
        wait(&both);
        player.subtitle(crate::subtitles::Lane::Primary, None);
        wait(&|s| s.primary.styled.is_none() && s.primary.track.is_none());
        player.stop().join().unwrap();
    }
}

#[test]
fn static_and_moving_events_reuse_subtitle_pixels() {
    let mut renderer = Renderer::new(
        b"[Script Info]\nScriptType: v4.00+\nPlayResX: 640\nPlayResY: 360\n",
        std::iter::empty(),
    )
    .unwrap();
    renderer.push(
        c"0,0,Default,,0,0,0,,{\\move(100,180,500,180,1000,3000)\\an5}Test",
        Duration::ZERO,
        Duration::from_secs(4),
    );
    let mut frame = |ms| {
        renderer
            .render(Duration::from_millis(ms), [640, 360], Style::default())
            .unwrap()
    };
    let first = frame(200);
    assert!(!first.runs.is_empty());
    assert!(Arc::ptr_eq(&first, &frame(400)));
    let moved = frame(2000);
    assert_eq!(moved.runs.len(), first.runs.len());
    for (a, b) in first.runs.iter().zip(&moved.runs) {
        assert!(b.offset[0] > a.offset[0]);
        assert_eq!(a.bitmap.pixel_blob().id(), b.bitmap.pixel_blob().id());
    }
    assert!(frame(4100).runs.is_empty());
}
