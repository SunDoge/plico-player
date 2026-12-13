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
    check_playback(
        &root,
        &["styled.mp4", "embedded.mkv", "sign.mp4", "signs.mkv"],
    );
}

#[test]
#[cfg(target_os = "linux")]
#[ignore = "tools/test-ass.sh disables system fonts for this process"]
fn isolated_movie_fonts_from_mkv_attachments() {
    let root = std::path::PathBuf::from(std::env::var_os("PLICO_TEST_ASS").unwrap());
    check_playback(&root, &["attached.mkv"]);
}

fn check_playback(root: &std::path::Path, files: &[&str]) {
    for &file in files {
        let player = Playback::open(
            &root.join(file),
            Start {
                #[cfg(any(target_os = "linux", target_os = "macos"))]
                hardware_decode: true,
                #[cfg(any(target_os = "linux", target_os = "macos"))]
                keep_awake: Default::default(),
                web_title: None,
                web_audio: None,
                geometry: Default::default(),
                angle: None,
                caption_setup: Default::default(),
                soundtracks: None,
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
                position: if file.starts_with("sign") {
                    Duration::from_millis(30_200)
                } else {
                    Duration::from_secs(2)
                },
                paused: true,
            },
            None,
            #[cfg(target_os = "linux")]
            None,
        )
        .unwrap();
        if file.ends_with(".mkv") {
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
        if file.starts_with("sign") {
            wait(&both);
            player.seek(Duration::from_millis(12_760));
            wait(&|s| {
                s.position < Duration::from_secs(13)
                    && s.primary.styled.as_ref().is_some_and(|layer| {
                        color(layer, yellow).is_some() && color(layer, cyan).is_none()
                    })
            });
            player.seek(Duration::from_millis(30_200));
            wait(&both);
            player.stop().join().unwrap();
            continue;
        }
        if file == "attached.mkv" {
            let tracks = wait(&both).tracks;
            assert!(tracks.has_font_attachments);
            let external = tracks
                .subtitles
                .iter()
                .position(|t| t.external.is_some())
                .unwrap();
            let embedded = tracks
                .subtitles
                .iter()
                .position(|t| t.external.is_none())
                .unwrap();
            for track in [embedded, external] {
                player.subtitle(crate::subtitles::Lane::Primary, Some(track));
                wait(&|s| s.primary.track == Some(track) && both(s));
            }
        }
        let frame = wait(&both);
        assert_eq!(frame.primary.caption.as_deref(), Some("North\nSouth"));
        let first = frame.primary.styled.unwrap();
        assert_eq!(first.size, [1920, 1080]);
        assert!(color(&first, yellow).unwrap().offset[1] < 180);
        assert!(color(&first, cyan).unwrap().offset[1] > 810);
        assert!(color(&first, [0, 0, 0]).is_some());
        let width = |l: &Layer| color(l, cyan).unwrap().bitmap.dimensions()[0];
        player.set_caption_style(
            Style {
                scale: 150,
                lift: 0,
                ..Default::default()
            }
            .into(),
        );
        wait(&|s| both(s) && width(s.primary.styled.as_ref().unwrap()) > width(&first));
        player.adjust_delay(crate::subtitles::Lane::Primary, Some(3000));
        wait(&|s| s.primary.timing.delay_ms == 3000 && s.primary.styled.is_none());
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

#[test]
#[ignore = "run tools/test-ass.sh with FFmpeg and libass"]
fn styled_subtitles_keep_long_signs_across_external_seeks() {
    use crate::ffmpeg::{Captions, Source};

    let root = std::path::PathBuf::from(std::env::var_os("PLICO_TEST_ASS").unwrap());
    let path =
        std::ffi::CString::new(root.join("sign.ass").as_os_str().as_encoded_bytes()).unwrap();
    let mut reader = Captions::open(
        Source::local(&path),
        -1,
        None,
        Duration::from_secs(30),
        None,
    )
    .unwrap();
    for ms in [30_200, 46_000, 12_750, 200, 30_200] {
        let at = Duration::from_millis(ms);
        reader.seek(at).unwrap();
        while reader.needs_data(at) {
            reader.at(at).unwrap();
        }
        let frame = reader
            .styled
            .as_mut()
            .unwrap()
            .render(at, [640, 360], Style::default())
            .unwrap();
        assert_eq!(
            color(&frame, [255, 255, 0]).is_some(),
            ms < 45_000,
            "sign at {ms}"
        );
        assert_eq!(
            color(&frame, [0, 255, 255]).is_some(),
            ms == 30_200,
            "dialogue at {ms}"
        );
        let dialogue = reader.at(at).unwrap();
        match ms {
            30_200 => {
                let joined = dialogue.unwrap();
                assert_eq!(&*joined, "Sign\nDialogue");
                assert!(Arc::ptr_eq(&joined, &reader.at(at).unwrap().unwrap()));
                assert_eq!(
                    reader.at(Duration::from_millis(30_500)).unwrap().as_deref(),
                    Some("Sign")
                );
            }
            46_000 => assert!(dialogue.is_none()),
            _ => assert_eq!(dialogue.as_deref(), Some("Sign")),
        }
    }
}

#[test]
fn uhd_subtitles_follow_video_and_bound_dense_drawings() {
    let mut renderer = Renderer::new(
        b"[Script Info]\nScriptType: v4.00+\nPlayResX: 640\nPlayResY: 360\n",
        std::iter::empty(),
    )
    .unwrap();
    renderer.push(
        c"0,0,Default,,0,0,0,,{\\pos(320,180)\\an5}Subtitle",
        Duration::ZERO,
        Duration::from_secs(5),
    );
    let mut sample = |size| {
        renderer
            .render(Duration::ZERO, size, Style::default())
            .unwrap()
    };
    let hd = sample([1920, 1080]);
    let uhd = sample([3840, 2160]);
    assert_eq!(uhd.size, [3840, 2160]);
    let width = |layer: &Layer| {
        layer
            .runs
            .iter()
            .map(|r| r.bitmap.dimensions()[0])
            .max()
            .unwrap()
    };
    assert!(width(&uhd) > width(&hd) * 3 / 2);
    assert_eq!(sample([1440, 2560]).size, [1440, 2560]);
    assert_eq!(sample([7680, 4320]).size, [3840, 2160]);

    renderer.clear();
    for i in 0..2 {
        let event = std::ffi::CString::new(format!(
            r"{i},0,Default,,0,0,0,,{{\an7\pos(0,0)\bord0\shad0\p1}}m 0 0 l 600 0 600 300 0 300"
        ))
        .unwrap();
        renderer.push(&event, Duration::ZERO, Duration::from_secs(2));
    }
    let mut sample = |at| {
        renderer
            .render(Duration::from_millis(at), [3840, 2160], Style::default())
            .unwrap()
    };
    let dense = sample(0);
    assert_eq!(dense.size, [1920, 1080]);
    assert!(!dense.runs.is_empty());
    assert!(Arc::ptr_eq(&dense, &sample(100)));
    assert!(sample(2500).runs.is_empty());
}
