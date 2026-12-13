use super::*;
use plico_tree::TreeTester;

#[test]
fn rejects_file_urls_and_closes_without_replacing_the_queue() {
    let mut app = TreeTester::new(PlayerView::default());
    app.view_mut().apply(Action::Url);
    app.frame();
    app.type_text("file:///tmp/local.mp4");
    app.press_key("Enter");
    assert!(app.has_text("Enter an HTTP or HTTPS media URL"));
    assert!(app.view().url.is_some());
    app.press_key("Escape");
    assert!(app.view().url.is_none());
    assert!(app.view().playback.is_none());
}

#[test]
fn append_url_preserves_current_item() {
    let mut view = PlayerView::default();
    view.list.append(vec!["one.mp4".into(), "two.mp4".into()]);
    view.list.current = 1;
    view.apply(Action::Url);
    let mut app = plico_tree::TreeTester::new(view);
    app.type_text("https://example.test/audio?token=1");
    app.click("Add to playlist");
    assert_eq!(app.view().list.files.len(), 3);
    assert_eq!(app.view().list.current, 1);
    assert!(app.view().playback.is_none());
    assert!(app.view().url.is_none());
}

#[test]
#[ignore = "requires yt-dlp"]
fn web_page_cancel_reaps_pending_extractor() {
    use std::{net::TcpListener, time::Instant};
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let mut player = PlayerView::default();
    player.apply(Action::Url);
    let mut app = plico_tree::TreeTester::new(player);
    app.type_text(&format!(
        "http://{}/pending",
        listener.local_addr().unwrap()
    ));
    app.click("Web page (yt-dlp)");
    app.click("Resolve");
    let start = Instant::now();
    let _pending = loop {
        if let Ok((socket, _)) = listener.accept() {
            break socket;
        }
        assert!(start.elapsed() < Duration::from_secs(8));
        std::thread::sleep(Duration::from_millis(20));
    };
    let start = Instant::now();
    app.press_key("Escape");
    assert!(app.view().url.is_none());
    assert!(app.view().playback.is_none());
    while app
        .view()
        .stopping
        .iter()
        .any(|worker| !worker.is_finished())
    {
        assert!(start.elapsed() < Duration::from_secs(2));
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn editing_page_invalidates_resolved_links() {
    let page = "https://example.test/page";
    let mut player = PlayerView::default();
    player.url = Some(Dialog {
        web: true,
        input: page.into(),
        lookup: Some((
            page.into(),
            State::Done(Ok(resolve::Streams {
                title: None,
                height: None,
                video: "https://cdn.test/clip?signature=secret".into(),
                audio: None,
            })),
        )),
        ..Default::default()
    });
    let mut app = plico_tree::TreeTester::new(player);
    assert!(app.has_text("Stream from cdn.test"));
    app.type_text("2");
    assert!(app.view().url.as_ref().unwrap().lookup.is_none());
    assert!(app.find("Resolve").is_some());
    app.press_key("Escape");
    assert!(app.view().list.files.is_empty());
}

#[test]
#[ignore = "requires yt-dlp, Internet, audio output and Vulkan"]
fn live_bilibili_separate_audio_video() {
    use plico_renderer::FrameSource;
    use std::time::Instant;
    let mut player = PlayerView::default();
    player.apply(Action::Url);
    let mut app = plico_tree::TreeTester::new(player);
    app.type_text("BV1xx411c7mD");
    app.click("Load Bilibili danmaku");
    app.click("Resolve");
    let start = Instant::now();
    while app.find("Open").is_none() {
        assert!(start.elapsed() < Duration::from_secs(32), "resolver failed");
        std::thread::sleep(Duration::from_millis(50));
        app.source.poll_async();
        app.advance(Duration::from_millis(50));
    }
    assert!(app.view().playback.is_none());
    app.click("Open");
    let view = app.view_mut();
    assert!(view.list.web[&0].audio.is_some());
    assert!(view.list.web[&0].title.is_some());
    assert_eq!(view.list.web[&0].bili.as_deref(), Some("BV1xx411c7mD"));
    let start = Instant::now();
    loop {
        view.poll_updates();
        let snapshot = view.playback.as_ref().unwrap().snapshot();
        assert_ne!(
            snapshot.state,
            crate::playback::State::Failed,
            "{:?}",
            snapshot.error
        );
        if snapshot.frame.is_some()
            && snapshot.position > Duration::from_millis(500)
            && view.danmaku.loaded()
        {
            assert!(snapshot.audio.is_some(), "{:?}", snapshot.error);
            assert_eq!(snapshot.tracks.title, view.list.web[&0].title);
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(25),
            "{:?}",
            snapshot.error
        );
        std::thread::sleep(Duration::from_millis(15));
    }

    view.apply(Action::SetPlaying(false));
    crate::view::tests::wait(view, &mut |s| s.state == crate::playback::State::Paused);
    let at = view.playback.as_ref().unwrap().snapshot().position;
    view.apply(Action::RefreshPage);
    app.source.request_rebuild();
    app.frame();
    app.click("Stream quality");
    app.click("Up to 360p");
    app.click("Resolve");
    let start = Instant::now();
    while app.find("Apply stream").is_none() {
        assert!(
            start.elapsed() < Duration::from_secs(32),
            "quality change lookup failed"
        );
        std::thread::sleep(Duration::from_millis(50));
        app.source.poll_async();
        app.advance(Duration::from_millis(50));
    }
    assert_eq!(app.view().list.web[&0].max_height, None);
    app.click("Apply stream");
    let view = app.view_mut();
    assert_eq!(view.list.web[&0].max_height, Some(360));
    let start = Instant::now();
    let snapshot = loop {
        view.poll_updates();
        let state = view.playback.as_ref().unwrap().snapshot();
        if state.frame.is_some() && state.state == crate::playback::State::Paused {
            break state;
        }
        assert!(
            state.state != crate::playback::State::Failed
                && start.elapsed() < Duration::from_secs(25),
            "{:?} {:?} {:?}",
            state.state,
            state.position,
            state.error
        );
        std::thread::sleep(Duration::from_millis(10));
    };
    assert!(snapshot.frame.unwrap().dimensions()[1] <= 360);
    assert_eq!(snapshot.position, at);
    assert!(snapshot.audio.is_some());
    assert!(view.danmaku.loaded());
}

#[test]
fn refresh_cancellation_keeps_current_entry_and_hides_private_urls() {
    let mut view = PlayerView::default();
    let url = PathBuf::from("https://video.test/file?ticket=private");
    let page = PathBuf::from("https://origin.test/page?session=secret");
    view.list.append(vec![url.clone()]);
    view.path = Some(url.clone());
    view.list.web.insert(
        0,
        playlist::WebEntry {
            page: page.clone(),
            max_height: Some(720),
            ..Default::default()
        },
    );
    view.apply(Action::RefreshPage);
    view.url.as_mut().unwrap().lookup = Some((
        page,
        State::Done(Ok(resolve::Streams {
            title: None,
            height: Some(720),
            video: "https://new.test/file?token=hidden".into(),
            audio: None,
        })),
    ));
    let mut app = TreeTester::new(view);
    assert!(app.has_text("Source · origin.test"));
    assert!(app.has_text("720p · Stream from new.test"));
    assert!(app.find("Media URL").is_none());
    assert!(app.find("Add to playlist").is_none());
    assert!(app.find("Apply stream").is_some());
    app.click("Stream quality");
    app.click("Up to 480p");
    assert!(app.view().url.as_ref().unwrap().lookup.is_none());
    assert!(app.find("Resolve").is_some());
    app.click("Cancel");
    assert!(app.view().url.is_none());
    assert_eq!(app.view().list.files, [url]);
    assert_eq!(app.view().list.web[&0].max_height, Some(720));
}

#[test]
fn ending_session_invalidates_pending_page_replacement() {
    let mut view = PlayerView::default();
    view.list.append(vec!["https://cdn.test/movie".into()]);
    view.list.web.insert(
        0,
        playlist::WebEntry {
            page: "https://example.test/video".into(),
            ..Default::default()
        },
    );
    view.apply(Action::RefreshPage);
    assert!(view.url.is_some());
    view.stop();
    assert!(view.url.is_none());
}
