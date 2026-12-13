use super::*;
use std::{net::TcpListener, thread, time::Instant};

#[test]
#[ignore = "tools/test-network.sh supplies a fast-start MP4 with embedded captions"]
fn network_playback_subtitle_search_requires_confirmation_and_can_cancel() {
    let data = std::fs::read(std::env::var_os("PLICO_TEST_WEB_CAPTIONS").unwrap()).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = PathBuf::from(format!(
        "http://{}/movie.mp4?ticket=test",
        listener.local_addr().unwrap()
    ));
    listener.set_nonblocking(true).unwrap();
    let (stop, rx) = mpsc::channel();
    let (held, stalled) = mpsc::channel();
    let stall = Arc::new(AtomicBool::new(false));
    let flag = stall.clone();
    let server = thread::spawn(move || {
        while matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)) {
            match listener.accept() {
                Ok((socket, _)) if flag.load(Ordering::Relaxed) => held.send(socket).unwrap(),
                Ok((socket, _)) => crate::view::stream::tests::serve_range(socket, &data),
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(3))
                }
                Err(e) => panic!("{e}"),
            }
        }
    });
    fn wait(view: &mut PlayerView, ready: impl Fn(&PlayerView, &Snapshot) -> bool) {
        let start = Instant::now();
        loop {
            view.poll_updates();
            let s = view.playback.as_ref().unwrap().snapshot();
            assert!(s.error.is_none(), "{:?}", s.error);
            if s.state == State::Paused && s.frame.is_some() && ready(view, &s) {
                return;
            }
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "at {:?}, track {:?}, text {:?}",
                s.position,
                s.primary.track,
                s.primary.caption
            );
            thread::sleep(Duration::from_millis(5));
        }
    }
    let mut view = PlayerView::default();
    view.open(url, Some((Duration::from_secs(2), false)));
    wait(&mut view, |_, s| s.seekable);
    view.apply(Action::Subtitle(Lane::Primary, Some(0)));
    wait(&mut view, |_, s| {
        s.primary.caption.as_deref() == Some("Hello")
    });
    stall.store(true, Ordering::Relaxed);
    view.apply(Action::StepCue(true));
    assert!(matches!(
        view.transcript.indices[0].scan,
        Scan::Confirm(None)
    ));
    assert!(stalled.recv_timeout(Duration::from_millis(100)).is_err());
    let mut app = plico_tree::TreeTester::with_viewport(view, plico_tree::Size::new(1024., 720.));
    app.frame();
    app.click("Index stream");
    let socket = stalled.recv_timeout(Duration::from_secs(2)).unwrap();
    app.frame();
    app.click("Cancel scan");
    let view = app.view_mut();
    wait(view, |v, _| v.stopping.iter().all(|h| h.is_finished()));
    assert_eq!(
        view.playback.as_ref().unwrap().snapshot().position,
        Duration::from_secs(2)
    );
    assert!(matches!(
        view.transcript.indices[0].scan,
        Scan::Confirm(None)
    ));
    drop(socket);
    stall.store(false, Ordering::Relaxed);
    app.frame();
    app.click("Index stream");
    let view = app.view_mut();
    wait(view, |v, _| {
        if let Scan::Confirm(Some(msg)) = &v.transcript.indices[0].scan {
            panic!("{msg}");
        }
        matches!(v.transcript.indices[0].scan, Scan::Ready)
    });
    let index = &mut view.transcript.indices[0];
    index.query = "second".into();
    index.filter();
    assert_eq!(index.matches, [1]);
    view.apply(Action::StepCue(true));
    wait(view, |_, s| {
        s.position == Duration::from_secs(6) && s.primary.caption.as_deref() == Some("Second line")
    });
    stop.send(()).unwrap();
    server.join().unwrap();
}

#[test]
#[ignore = "tools/test-network.sh supplies MKV subtitles"]
fn network_playback_subtitle_scan_mkv() {
    let path =
        PathBuf::from(std::env::var_os("PLICO_TEST_WEB_CAPTIONS").unwrap()).with_extension("mkv");
    let (url, listener) = crate::ffmpeg::serve_once("sample.mkv", std::fs::read(path).unwrap());
    let io = Arc::new(StreamIo::new(|_| {}));
    let cues = Captions::index_source(
        Source {
            path: &url,
            io: Some(&io),
        },
        1,
        None,
        &AtomicBool::new(false),
    )
    .unwrap();
    listener.join().unwrap();
    let cues = cues.cues;
    assert_eq!(cues.len(), 2);
    assert_eq!(cues[1].start, Duration::from_secs(6));
    assert_eq!(&*cues[1].text, "Second line");
}

#[test]
fn network_playback_subtitle_scan_rejects_nested_playlists() {
    let nested = TcpListener::bind("127.0.0.1:0").unwrap();
    nested.set_nonblocking(true).unwrap();
    let body = format!(
        "#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4,\nhttp://{}/nested.ts\n#EXT-X-ENDLIST\n",
        nested.local_addr().unwrap()
    );
    let (url, listener) = crate::ffmpeg::serve_once("list.m3u8", body.into_bytes());
    let io = Arc::new(StreamIo::new(|_| {}));
    let result = Captions::index_source(
        Source {
            path: &url,
            io: Some(&io),
        },
        1,
        None,
        &AtomicBool::new(false),
    );
    listener.join().unwrap();
    assert!(result.is_err());
    assert_eq!(
        nested.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}
