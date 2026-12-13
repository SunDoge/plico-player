use super::*;
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::mpsc,
    thread,
    time::Instant,
};

fn start_response(mut stream: TcpStream, bytes: usize) -> (TcpStream, usize) {
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let mut request = [0; 4096];
    let mut n = 0;
    while !request[..n].windows(4).any(|s| s == b"\r\n\r\n") {
        let read = stream.read(&mut request[n..]).unwrap();
        assert_ne!(read, 0);
        n += read;
    }
    assert!(request.starts_with(b"GET /movie.mp4?ticket=test "));
    let offset = std::str::from_utf8(&request[..n])
        .unwrap()
        .lines()
        .find_map(|line| line.strip_prefix("Range: bytes="))
        .map(|range| range.split_once('-').unwrap().0.parse::<usize>().unwrap())
        .unwrap_or_default();
    assert!(offset < bytes);
    write!(stream, "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nContent-Type: video/mp4\r\nContent-Range: bytes {offset}-{}/{bytes}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",bytes-1,bytes-offset).unwrap();
    (stream, offset)
}

fn wait(view: &mut PlayerView, ready: impl Fn(&Snapshot) -> bool) -> Snapshot {
    let start = Instant::now();
    loop {
        view.poll_updates();
        let s = view.playback.as_ref().unwrap().snapshot();
        if ready(&s) {
            return s;
        }
        assert!(
            start.elapsed() < Duration::from_secs(7),
            "{:?} at {:?}, buffering={}, error={:?}",
            s.state,
            s.position,
            s.buffering,
            s.error
        );
        thread::sleep(Duration::from_millis(4));
    }
}

#[test]
#[ignore = "tools/test-network.sh supplies a seekable fast-start MP4"]
fn network_playback_stall_resume_disconnect_and_retry() {
    let data = std::fs::read(std::env::var_os("PLICO_TEST_STREAM").unwrap()).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let path = PathBuf::from(format!(
        "http://{}/movie.mp4?ticket=test",
        listener.local_addr().unwrap()
    ));
    let (tx, rx) = mpsc::channel();
    let server = thread::spawn(move || {
        let (mut stream, offset) = start_response(listener.accept().unwrap().0, data.len());
        assert_eq!(offset, 0);
        stream.write_all(&data[..data.len() / 8]).unwrap();
        rx.recv_timeout(Duration::from_secs(9)).unwrap();
        stream
            .write_all(&data[data.len() / 8..data.len() / 4])
            .unwrap();
        rx.recv_timeout(Duration::from_secs(9)).unwrap();
        drop(stream);
        // A failed reconnect must not reset the offset for the next retry.
        let (mut unavailable, _) = listener.accept().unwrap();
        let mut request = [0; 2048];
        assert!(unavailable.read(&mut request).unwrap() > 0);
        unavailable.write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
        drop(unavailable);
        listener.set_nonblocking(true).unwrap();
        while matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)) {
            match listener.accept() {
                Ok((socket, _)) => {
                    let (mut retry, offset) = start_response(socket, data.len());
                    let _ = retry.write_all(&data[offset..]);
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(5))
                }
                Err(e) => panic!("{e}"),
            }
        }
    });
    let mut player = PlayerView::with_files(vec![path.clone(), PathBuf::from("not-next.mp4")]);
    player.select(0);
    let dir = tempfile::tempdir().unwrap();
    let playback = player.playback.as_ref().unwrap();
    for (lane, name, delay) in [
        (Lane::Primary, "first", 300),
        (Lane::Secondary, "second", -200),
    ] {
        let path = dir.path().join(format!("{name}.srt"));
        std::fs::write(&path, format!("1\n00:00:00,000 --> 00:00:10,000\n{name}\n")).unwrap();
        playback.attach(lane, path);
        playback.adjust_delay(lane, Some(delay));
    }
    playback.tool(VideoTool::VideoSettings(crate::playback::VideoSettings {
        mirror: true,
        ..Default::default()
    }));
    let stalled = wait(&mut player, |s| s.buffering && s.frame.is_some());
    assert!(stalled.seekable);
    assert_eq!(stalled.secondary.caption.as_deref(), Some("second"));
    assert_eq!(stalled.primary.caption.as_deref(), Some("first"));
    assert!(stalled.position > Duration::from_millis(300));
    thread::sleep(Duration::from_millis(350));
    assert_eq!(
        player.playback.as_ref().unwrap().snapshot().position,
        stalled.position
    );
    tx.send(()).unwrap();
    let resumed = wait(&mut player, |s| {
        !s.buffering && s.position > stalled.position + Duration::from_millis(150)
    });
    assert!(
        resumed.position < stalled.position + Duration::from_millis(500),
        "skipped over blocked IO: {:?} to {:?}",
        stalled.position,
        resumed.position
    );
    let second = wait(&mut player, |s| s.buffering);
    tx.send(()).unwrap();
    let failed = wait(&mut player, |s| s.state == State::Failed);
    assert!(!failed.buffering);
    assert_eq!(player.path.as_ref(), Some(&path));
    assert!(failed.position >= second.position);
    assert!(player.apply(Action::RetryStream));
    let unavailable = wait(&mut player, |s| s.state == State::Failed);
    assert!(unavailable.frame.is_none());
    assert!(player.apply(Action::RetryStream));
    let restored = wait(&mut player, |s| {
        s.state == State::Playing && s.frame.is_some()
    });
    assert!(restored.position.abs_diff(failed.position) < Duration::from_millis(300));
    assert!(restored.geometry.mirror);
    assert_eq!(restored.primary.delay_ms, 300);
    assert_eq!(restored.secondary.delay_ms, -200);
    assert_eq!(restored.primary.caption.as_deref(), Some("first"));
    assert_eq!(restored.secondary.caption.as_deref(), Some("second"));
    assert!(!restored.buffering);
    assert!(restored.error.is_none());
    assert!(!player.apply(Action::RetryStream));
    drop(tx);
    server.join().unwrap();
}

#[test]
fn network_playback_cancel_during_probe() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let path = PathBuf::from(format!(
        "http://{}/movie.mp4?ticket=test",
        listener.local_addr().unwrap()
    ));
    let mut player = PlayerView::default();
    let server = thread::spawn(move || {
        let (mut socket, _) = start_response(listener.accept().unwrap().0, 65536);
        let mut byte = [0];
        assert_eq!(socket.read(&mut byte).unwrap(), 0);
    });
    player.open(path, None);
    wait(&mut player, |s| s.buffering && s.state == State::Loading);
    let start = Instant::now();
    assert!(player.apply(Action::CancelStream));
    assert!(player.path.is_none() && player.playback.is_none());
    drop(player);
    assert!(start.elapsed() < Duration::from_secs(2));
    server.join().unwrap();
}

#[test]
#[ignore = "tools/test-network.sh supplies HLS segments"]
fn network_playback_hls_seeks_without_byte_ranges() {
    let dir = PathBuf::from(std::env::var_os("PLICO_TEST_STREAM").unwrap());
    let playlist = std::fs::read(dir.with_file_name("stream.m3u8")).unwrap();
    let segments: Vec<_> = (0..6)
        .map(|i| std::fs::read(dir.with_file_name(format!("stream{i}.ts"))).unwrap())
        .collect();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let path = PathBuf::from(format!(
        "http://{}/stream.m3u8",
        listener.local_addr().unwrap()
    ));
    let (stop, rx) = mpsc::channel::<()>();
    let server = thread::spawn(move || {
        listener.set_nonblocking(true).unwrap();
        while matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)) {
            let (mut socket, _) = match listener.accept() {
                Ok(s) => s,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(5));
                    continue;
                }
                Err(e) => panic!("{e}"),
            };
            socket
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut request = String::new();
            std::io::BufRead::read_line(&mut std::io::BufReader::new(&socket), &mut request)
                .unwrap();
            let filename = request.split_whitespace().nth(1).unwrap();
            let (mime, bytes) = if filename == "/stream.m3u8" {
                ("application/vnd.apple.mpegurl", &playlist)
            } else {
                let index: usize = filename
                    .strip_prefix("/stream")
                    .unwrap()
                    .strip_suffix(".ts")
                    .unwrap()
                    .parse()
                    .unwrap();
                ("video/mp2t", &segments[index])
            };
            write!(
                socket,
                "HTTP/1.0 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {}\r\n\r\n",
                bytes.len()
            )
            .unwrap();
            let _ = socket.write_all(bytes);
        }
    });
    let mut player = PlayerView::default();
    player.open(path, Some((Duration::ZERO, false)));
    let start = wait(&mut player, |s| s.frame.is_some());
    assert_eq!(start.duration, Some(Duration::from_secs(12)));
    assert!(start.seekable);
    for (second, channel) in [(9, 2), (2, 0)] {
        let time = Duration::from_secs(second);
        player.playback.as_ref().unwrap().seek(time);
        wait(&mut player, |s| {
            s.position == time
                && s.state == State::Paused
                && matches!(&s.frame, Some(Picture::Bitmap(b)) if b.pixels()[channel]>190 && b.pixels()[2-channel]<60)
        });
    }
    drop(stop);
    server.join().unwrap();
}

#[test]
#[ignore = "tools/test-music.sh supplies bilingual MP4s and a private audio sink"]
fn retry_paused_with_reordered_audio_and_missing_subtitle() {
    use crate::language::Language;
    use std::sync::atomic::{AtomicBool, Ordering};
    let root = PathBuf::from(std::env::var_os("PLICO_TEST_MUSIC").unwrap());
    let original = std::fs::read(root.join("first.mp4")).unwrap();
    let replacement = std::fs::read(root.join("second.mp4")).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let path = PathBuf::from(format!(
        "http://{}/movie.mp4?ticket=test",
        listener.local_addr().unwrap()
    ));
    let replace = std::sync::Arc::new(AtomicBool::new(false));
    let changed = replace.clone();
    let (stop, rx) = mpsc::channel::<()>();
    let server = thread::spawn(move || {
        listener.set_nonblocking(true).unwrap();
        let mut held = Vec::new();
        while matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)) {
            match listener.accept() {
                Ok((socket, _)) => {
                    let retry = changed.load(Ordering::Acquire);
                    let data = if retry { &replacement } else { &original };
                    let (mut socket, offset) = start_response(socket, data.len());
                    if retry {
                        let _ = socket.write_all(&data[offset..]);
                    } else {
                        if offset < data.len() / 3 {
                            let _ = socket.write_all(&data[offset..data.len() / 3]);
                        }
                        held.push(socket);
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(5))
                }
                Err(e) => panic!("{e}"),
            }
        }
    });
    let mut player = PlayerView::default();
    player.settings.languages.audio = Language::English;
    player.open(path, Some((Duration::ZERO, false)));
    let paused = wait(&mut player, |s| {
        s.state == State::Paused && s.frame.is_some()
    });
    assert_eq!(paused.audio, Some(1));
    let playback = player.playback.as_ref().unwrap();
    playback.audio(Some(2));
    playback.adjust_audio_delay(Some(150));
    for (lane, name) in [(Lane::Primary, "removed"), (Lane::Secondary, "kept")] {
        let file = root.join(format!("{name}.srt"));
        std::fs::write(&file, format!("1\n00:00:00,000 --> 00:00:12,000\n{name}\n")).unwrap();
        playback.attach(lane, file);
    }
    wait(&mut player, |s| {
        s.audio == Some(2)
            && s.audio_delay_ms == 150
            && s.secondary.track.is_some()
            && s.primary.track.is_some()
    });
    std::fs::remove_file(root.join("removed.srt")).unwrap();
    player
        .playback
        .as_ref()
        .unwrap()
        .seek(Duration::from_secs(10));
    wait(&mut player, |s| s.buffering);
    replace.store(true, Ordering::Release);
    assert!(player.apply(Action::RetryStream));
    let restored = wait(&mut player, |s| {
        s.state == State::Paused && s.frame.is_some()
    });
    assert_eq!(restored.audio, Some(1));
    assert_eq!(restored.tracks.audio[0].language, Some(Language::Japanese));
    assert_eq!(restored.audio_delay_ms, 150);
    assert!(restored.primary.track.is_none());
    assert_eq!(restored.secondary.caption.as_deref(), Some("kept"));
    assert!(restored.error.is_some());
    drop(stop);
    server.join().unwrap();
}

#[test]
#[ignore = "tools/test-network.sh supplies a seekable fast-start MP4"]
fn network_playback_mixed_playlist_waits_for_consent_then_switches_to_local() {
    let movie = PathBuf::from(std::env::var_os("PLICO_TEST_STREAM").unwrap());
    let data = std::fs::read(&movie).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!(
        "http://{}/movie.mp4?ticket=test",
        listener.local_addr().unwrap()
    );
    let list = movie.with_file_name("mixed.m3u");
    std::fs::write(&list, format!("{url}\nnetwork.mp4\n")).unwrap();
    let mut view = PlayerView::with_files(vec![list]);
    view.set_gpu_context(None);
    let start = Instant::now();
    while view.queue_task.is_some() {
        view.poll_updates();
        assert!(start.elapsed() < Duration::from_secs(4));
        thread::sleep(Duration::from_millis(4));
    }
    assert!(view.list_review.is_some());
    assert!(view.playback.is_none());
    listener.set_nonblocking(true).unwrap();
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    let server = thread::spawn(move || {
        let start = Instant::now();
        loop {
            match listener.accept() {
                Ok((socket, _)) => {
                    socket.set_nonblocking(false).unwrap();
                    let (mut stream, offset) = start_response(socket, data.len());
                    let _ = stream.write_all(&data[offset..]);
                    break;
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(start.elapsed() < Duration::from_secs(6));
                    thread::sleep(Duration::from_millis(4));
                }
                Err(e) => panic!("{e}"),
            }
        }
    });
    view.apply(Action::ReviewList(true));
    wait(&mut view, |s| s.frame.is_some());
    assert_eq!(view.path.as_ref().unwrap().as_os_str(), url.as_str());
    view.apply(Action::Skip(true));
    wait(&mut view, |s| s.frame.is_some());
    assert_eq!(view.path.as_ref(), Some(&movie));
    server.join().unwrap();
}
