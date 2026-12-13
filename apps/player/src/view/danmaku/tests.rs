use super::*;
use plico_tree::{Size, TreeTester};
use timeline::ROWS;

const XML: &str = r#"<i>
<d p="2,6,25,255">reverse</d>
<d p="0,5,25,16711680">A &amp; B</d>
<d p="0,4,25,255">bottom</d>
<d p="1,1,25,255">中文</d>
<d p="1,7,25,255">advanced</d>
<d p="NaN,1,25,255">bad</d>
</i>"#;

#[test]
fn seek_is_stateless_and_modes_follow_media_time() {
    let track = Track::parse(XML).unwrap();
    assert!(track.window(40.).is_empty());
    let items = track.window(3.);
    assert_eq!(items.len(), 4);
    assert_eq!(items[0].color, [255, 0, 0]);
    assert_eq!(&*items[0].text, "A & B");
    assert_eq!(items[0].x(1., 0.2), Some(0.4));
    assert_eq!(items[0].x(4., 0.2), None);
    assert_eq!(items[1].row, ROWS - 1);
    assert!(items[2].x(3., 0.2) < items[2].x(2., 0.2));
    assert!(items[3].x(3., 0.2) > items[3].x(2., 0.2));
    assert_eq!(track.window(0.).len(), 2);
    assert!(
        Track::parse("<!DOCTYPE i [<!ENTITY x 'text'>]><i><d p='0,1,25,0'>&x;</d></i>").is_err()
    );
}

#[test]
fn dense_bursts_have_distinct_rows_and_repeats_can_return() {
    let mut xml = String::from("<i>");
    for i in 0..ROWS + 5 {
        xml += &format!("<d p='0,1,25,0'>{i}</d><d p='0,1,25,0'>{i}</d>");
    }
    xml += "<d p='6,1,25,0'>0</d></i>";
    let track = Track::parse(&xml).unwrap();
    assert_eq!(track.len(), ROWS + 1);
    for (i, c) in track.window(0.).iter().enumerate() {
        assert_eq!(c.row, i);
        assert_eq!(&*c.text, i.to_string());
    }
}

#[test]
fn loaded_sidebar_renders_and_toggle_preserves_track() {
    let mut view = PlayerView::default();
    view.apply(Action::ToggleDanmaku);
    view.danmaku.display.track = Some(Arc::new(Track::parse(XML).unwrap()));
    let mut app = TreeTester::with_viewport(view, Size::new(960., 620.));
    app.frame();
    for label in ["Show danmaku", "−0.5 s", "Reset", "+0.5 s"] {
        assert!(app.find(label).is_some(), "{label}");
    }
    app.view_mut().apply(Action::ToggleDanmaku);
    assert!(!app.view().danmaku.display.visible);
    assert!(app.view().danmaku.display.track.is_some());
}

#[test]
#[ignore = "tools/test-video.sh"]
fn video_tools_danmaku_load_and_switch() {
    let video = PathBuf::from(std::env::var_os("PLICO_TEST_VIDEO").unwrap());
    let mut view = PlayerView::default();
    view.open(video, Some((Duration::from_millis(500), false)));
    crate::view::tests::wait(&mut view, &mut |s| {
        s.frame.is_some() && s.state == State::Paused
    });
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("comments.XML");
    std::fs::write(&path, XML).unwrap();
    view.apply(Action::Open(vec![path.clone()]));
    let start = std::time::Instant::now();
    while view.danmaku.job.is_some() {
        view.poll_updates();
        assert!(start.elapsed() < Duration::from_secs(3));
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(view.danmaku.display.track.as_ref().unwrap().len(), 4);
    assert_eq!(
        view.playback.as_ref().unwrap().snapshot().position,
        Duration::from_millis(500)
    );
    view.choose_file(Picker::Danmaku);
    let req = view.take_effect().unwrap();
    view.complete_effect(EffectCompletion {
        id: req.id,
        op: req.payload.op(),
        result: EffectResult::DialogPaths(Some(vec![path.display().to_string()])),
    });
    assert!(view.danmaku.job.is_some());
    view.open(std::env::var_os("PLICO_TEST_PAL").unwrap().into(), None);
    assert!(view.danmaku.job.is_none() && view.danmaku.display.track.is_none());
}

#[test]
fn filters_reclaim_lanes_and_can_restore_the_original() {
    let mut xml = String::from("<i>");
    for i in 0..ROWS {
        xml += &format!("<d p='0,1,25,0'>Spam {i}</d>");
    }
    xml += "<d p='0,5,25,0'>keep</d><d p='1,4,25,0'>剧透</d></i>";
    let original = Track::parse(&xml).unwrap();
    assert_eq!(original.len(), ROWS);
    let filtered = original.filtered(timeline::Filter {
        keywords: " SPAM，剧透, ".into(),
        ..Default::default()
    });
    assert_eq!(filtered.len(), 1);
    assert_eq!(&*filtered.window(1.)[0].text, "keep");
    assert_eq!(filtered.filtered(Default::default()).len(), ROWS);
}

#[test]
fn refilter_preserves_timing_and_visibility_even_when_everything_is_hidden() {
    let mut dm = Danmaku::default();
    let track = Arc::new(Track::parse(XML).unwrap());
    dm.display.delay = 1500;
    dm.display.visible = false;
    dm.display.track = Some(track.clone());
    dm.start(
        Source::Filter(
            track,
            timeline::Filter {
                hide_moving: true,
                hide_bottom: true,
                hide_top: true,
                ..Default::default()
            },
        ),
        None,
    );
    let start = std::time::Instant::now();
    while !dm.poll() {
        assert!(start.elapsed() < Duration::from_secs(3));
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(dm.display.track.unwrap().len(), 0);
    assert_eq!(dm.display.delay, 1500);
    assert!(!dm.display.visible);
}

#[test]
fn sidebar_filters_and_restores_without_reloading() {
    let mut view = PlayerView::default();
    view.apply(Action::ToggleDanmaku);
    view.danmaku.display.track = Some(Arc::new(Track::parse(XML).unwrap()));
    let mut app = TreeTester::with_viewport(view, Size::new(1100., 1080.));
    app.frame();
    app.click("Danmaku area");
    app.click("Top 4 rows");
    app.click("Scrolling speed");
    app.click("Fast scrolling");
    app.click("Hide scrolling");
    app.click("Hide bottom");
    for (label, count) in [("Apply filters", 1), ("Clear filters", 4)] {
        app.click(label);
        let start = std::time::Instant::now();
        while app.view().danmaku.job.is_some() {
            app.view_mut().poll_updates();
            assert!(start.elapsed() < Duration::from_secs(3));
            std::thread::sleep(Duration::from_millis(5));
        }
        app.frame();
        let track = app.view().danmaku.display.track.as_ref().unwrap();
        assert_eq!(track.len(), count);
        if label == "Apply filters" {
            assert!(track.filter.area == timeline::Area::Third);
            assert!(track.filter.pace == timeline::Pace::Fast);
        } else {
            assert!(track.filter == timeline::Filter::default());
        }
    }
}

fn finish_job(dm: &mut Danmaku) {
    let start = std::time::Instant::now();
    while dm.job.is_some() {
        dm.poll();
        assert!(start.elapsed() < Duration::from_secs(3));
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(dm.error.is_none(), "{:?}", dm.error);
}

#[test]
fn automatic_discovery_ignores_urls_audio_and_unrelated_xml() {
    let mut dm = Danmaku::default();
    for path in ["https://example.org/movie.mp4", "song.flac"] {
        dm.discover(std::path::Path::new(path), None);
        assert!(dm.job.is_none());
    }
    let dir = tempfile::tempdir().unwrap();
    let video = dir.path().join("S01.E02.MKV");
    std::fs::write(video.with_extension("xml"), "<metadata/>").unwrap();
    std::fs::write(dir.path().join("S01.E01.xml"), XML).unwrap();
    dm.discover(&video, None);
    finish_job(&mut dm);
    assert!(!dm.loaded());
    std::fs::write(video.with_extension("xml"), XML).unwrap();
    dm.discover(&video, None);
    finish_job(&mut dm);
    assert_eq!(dm.display.track.as_ref().unwrap().len(), 4);
    dm.clear();
    std::fs::write(
        video.with_extension("danmaku.xml"),
        "<i><d p='0,1,25,0'>preferred</d></i>",
    )
    .unwrap();
    dm.discover(&video, None);
    finish_job(&mut dm);
    assert_eq!(dm.display.track.as_ref().unwrap().len(), 1);
    dm.discover(&video, None);
    dm.start(Source::Local(video.with_extension("xml")), None);
    finish_job(&mut dm);
    assert_eq!(dm.display.track.as_ref().unwrap().len(), 4);
}

#[test]
#[ignore = "tools/test-video.sh"]
fn video_tools_danmaku_sidecars_follow_playlist_only_when_enabled() {
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("Episode 1.mp4");
    let next = dir.path().join("Episode 2.mp4");
    for path in [&first, &next] {
        std::fs::copy(std::env::var_os("PLICO_TEST_VIDEO").unwrap(), path).unwrap();
    }
    std::fs::write(next.with_extension("xml"), XML).unwrap();
    let mut view = PlayerView::with_files(vec![first, next]);
    view.select(1);
    assert!(view.danmaku.job.is_none());
    assert!(!view.danmaku.loaded());
    view.apply(Action::Settings(settings::Settings {
        auto_danmaku: true,
        ..view.settings
    }));
    view.danmaku.display.opacity = 45;
    view.apply(Action::DanmakuChanged);
    assert_eq!(view.settings.danmaku_opacity, 45);
    view.select(0);
    view.select(1);
    crate::view::tests::wait(&mut view, &mut |s| s.frame.is_some());
    finish_job(&mut view.danmaku);
    assert!(view.danmaku.loaded());
    assert_eq!(view.danmaku.display.opacity, 45);
    assert!(view.panel.is_none());
    view.select(0);
    finish_job(&mut view.danmaku);
    assert!(!view.danmaku.loaded());
    assert_eq!(view.danmaku.display.opacity, 45);
}

#[test]
#[ignore = "tools/test-video.sh"]
fn video_tools_danmaku_duplicate_movies_have_distinct_attachments() {
    let dir = tempfile::tempdir().unwrap();
    let movie = PathBuf::from(std::env::var_os("PLICO_TEST_VIDEO").unwrap());
    let first = dir.path().join("first.xml");
    let second = dir.path().join("second.xml");
    std::fs::write(&first, XML).unwrap();
    std::fs::write(&second, "<i><d p='0,1,25,0'>second</d></i>").unwrap();
    let mut view = PlayerView::default();
    view.apply(Action::Open(vec![first.clone(), movie.clone()]));
    view.apply(Action::Append(vec![movie.clone(), second.clone()]));
    view.apply(Action::Append(vec![movie]));
    assert_eq!(view.list.files.len(), 3);
    for (i, expected) in [
        (0, Some(&first)),
        (1, Some(&second)),
        (2, None),
        (0, Some(&first)),
    ] {
        view.select(i);
        crate::view::tests::wait(&mut view, &mut |s| s.frame.is_some());
        finish_job(&mut view.danmaku);
        assert_eq!(view.danmaku.local.as_ref(), expected);
        assert_eq!(view.danmaku.loaded(), expected.is_some());
    }
    view.apply(Action::Open(vec![second.clone()]));
    let start = std::time::Instant::now();
    while view.danmaku.job.is_some() {
        view.poll_updates();
        assert!(start.elapsed() < Duration::from_secs(4));
        std::thread::sleep(Duration::from_millis(4));
    }
    assert_eq!(view.list.danmaku[&0], second);
    view.apply(Action::Open(vec![dir.path().join("missing.xml")]));
    while view.danmaku.job.is_some() {
        view.poll_updates();
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(4));
    }
    assert!(view.danmaku.error.is_some());
    assert_eq!(view.list.danmaku[&0], second);
    assert_eq!(view.danmaku.local.as_ref(), Some(&second));
}

#[test]
fn save_dialog_snapshots_original_xml_and_filtered_ass() {
    let dir = tempfile::tempdir().unwrap();
    for (label, ext) in [("Save XML…", "xml"), ("Export ASS…", "ass")] {
        let mut view = PlayerView::default();
        view.path = Some("Episode 1.mkv".into());
        view.apply(Action::ToggleDanmaku);
        view.danmaku.display.delay = 500;
        view.danmaku.display.track = Some(Arc::new(Track::parse(XML).unwrap().filtered(
            timeline::Filter {
                hide_bottom: true,
                ..Default::default()
            },
        )));
        let mut app = TreeTester::with_viewport(view, Size::new(1100., 1080.));
        app.frame();
        app.click(label);
        let view = app.view_mut();
        let request = view.take_effect().unwrap();
        let EffectPayload::DialogSave(dialog) = &request.payload else {
            panic!()
        };
        let name = format!("Episode 1.danmaku.{ext}");
        assert_eq!(dialog.default_name.as_ref(), Some(&name));
        let path = dir.path().join(name);
        view.danmaku.clear();
        view.complete_effect(EffectCompletion {
            id: request.id,
            op: request.payload.op(),
            result: EffectResult::DialogPaths(Some(vec![path.display().to_string()])),
        });
        drop(app);
        let bytes = std::fs::read_to_string(&path).unwrap();
        if ext == "xml" {
            assert_eq!(bytes, XML);
        } else {
            let file = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
            let cues =
                crate::ffmpeg::Captions::index(&file, -1, None, &Default::default()).unwrap();
            assert_eq!(
                cues.iter().map(|c| c.text.as_ref()).collect::<Vec<_>>(),
                ["A & B", "中文", "reverse"]
            );
            assert_eq!(cues[0].start, Duration::from_millis(500));
            assert_eq!(cues[0].end, Duration::from_millis(4500));
        }
        assert!(capture::write_subtitle(&path, ext, |_| Ok(())).is_err());
        assert_eq!(std::fs::read_to_string(path).unwrap(), bytes);
    }
}

#[test]
fn exported_ass_moves_both_ways_and_clips_negative_delay() {
    use crate::ffmpeg::{Captions, Source};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("motion.ass");
    let track = Track::parse(
        r#"<i>
        <d p="0,1,25,16711680">forward</d>
        <d p="0,6,25,255">reverse</d>
        <d p="0,5,25,65280">fixed</d>
        <d p="0,4,25,16777215">bottom</d>
        <d p="10,1,25,1">{\pos(0,0)}\N</d>
    </i>"#,
    )
    .unwrap();
    capture::write_subtitle(&path, "ass", |out| track.write_ass(out, -1000, 80)).unwrap();
    let script = std::fs::read_to_string(&path).unwrap();
    assert!(!script.contains(r"\pos(0,0)") && !script.contains(r"\N"));
    let file = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
    let mut reader = Captions::open(Source::local(&file), -1, None, Duration::ZERO, None).unwrap();
    let mut frame = |ms| {
        let time = Duration::from_millis(ms);
        reader.at(time).unwrap();
        reader
            .styled
            .as_mut()
            .unwrap()
            .render(time, [1280, 720], Default::default())
            .unwrap()
    };
    let first = frame(0);
    let second = frame(2000);
    let position = |layer: &crate::subtitles::Layer, rgb: [u8; 3]| {
        layer
            .runs
            .iter()
            .find(|run| {
                run.bitmap
                    .pixels()
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|p| p[..3] == rgb && p[3] == 204)
            })
            .unwrap()
            .offset
    };
    let red = [255, 0, 0];
    let blue = [0, 0, 255];
    let green = [0, 255, 0];
    assert!(position(&first, red)[0] > position(&second, red)[0]);
    assert!(position(&first, blue)[0] < position(&second, blue)[0]);
    assert_eq!(position(&first, green), position(&second, green));
    assert!(position(&first, [255; 3])[1] > 800);
    assert!(frame(8500).runs.is_empty());
}

#[test]
fn restricted_area_and_pace_reflow_lanes_and_export_the_same_motion() {
    use timeline::{Area, Filter, Pace};
    let long = "弹幕".repeat(40);
    let xml = format!(
        "<i><d p='0,1,25,1'>{long}</d><d p='0,4,25,2'>bottom</d><d p='0,5,25,3'>top</d><d p='0,6,25,4'>reverse</d><d p='0,1,25,5'>overflow</d><d p='3,1,25,6'>follower</d></i>"
    );
    let original = Track::parse(&xml).unwrap();
    let restricted = |pace| {
        original.filtered(Filter {
            area: Area::Third,
            pace,
            ..Default::default()
        })
    };
    let slow = restricted(Pace::Slow);
    let fast = restricted(Pace::Fast);
    assert_eq!(slow.len(), 4);
    assert_eq!(slow.window(0.)[1].row, 3);
    assert_eq!(slow.window(16.).len(), 4);
    assert!(fast.window(16.).is_empty());
    for (track, expected_x, end) in [(&slow, 0.75, "0:00:19.60"), (&fast, 0.5, "0:00:09.80")] {
        let first = &track.window(2.5)[0];
        assert_eq!(first.x(2.5, first.width()), Some(expected_x));
        let mut ass = Vec::new();
        track.write_ass(&mut ass, 0, 100).unwrap();
        let ass = String::from_utf8(ass).unwrap();
        assert!(ass.contains(&format!("Dialogue: 0,0:00:00.00,{end},")));
        assert!(ass.contains(r"\pos(640,218)"));
        assert!(!ass.contains("overflow"));
    }
    assert_eq!(slow.filtered(Filter::default()).len(), 6);
}
