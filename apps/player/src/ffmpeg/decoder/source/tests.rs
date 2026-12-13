use super::*;
use std::{
    ffi::CString,
    io::{Read, Write},
    net::TcpListener,
    thread,
};

#[test]
fn local_demuxer_cannot_open_a_network_connection() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = CString::new(format!(
        "http://{}/video.mp4",
        listener.local_addr().unwrap()
    ))
    .unwrap();
    listener.set_nonblocking(true).unwrap();
    assert!(Input::open(&url).is_err());
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[test]
fn interrupt_ends_stalled_http_probe() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = CString::new(format!("http://{}/stall", listener.local_addr().unwrap())).unwrap();
    let cancel = Arc::new(StreamIo::new(|_| {}));
    let flag = cancel.clone();
    let (done, rx) = std::sync::mpsc::channel();
    let worker = thread::spawn(move || {
        let result = Input::from_source(Source {
            path: &url,
            io: Some(&flag),
        });
        done.send(result.is_err()).unwrap();
    });
    listener.set_nonblocking(true).unwrap();
    let start = std::time::Instant::now();
    let mut socket = loop {
        if let Ok((stream, _)) = listener.accept() {
            break stream;
        }
        assert!(
            start.elapsed() < Duration::from_secs(3),
            "no HTTP connection"
        );
        thread::sleep(Duration::from_millis(10));
    };
    socket
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let mut header = [0; 10];
    socket.read_exact(&mut header).unwrap();
    assert_eq!(&header, b"GET /stall");
    socket
        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1024\r\n\r\n")
        .unwrap();
    cancel.cancel();
    assert!(rx.recv_timeout(Duration::from_secs(2)).unwrap());
    worker.join().unwrap();
}

#[test]
fn http_media_is_probed_and_decoded() {
    // One second of 8 kHz mono signed 16-bit silence.
    let mut wav = b"RIFF".to_vec();
    wav.extend(16036_u32.to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16_u32.to_le_bytes());
    wav.extend([1, 0, 1, 0]);
    wav.extend(8000_u32.to_le_bytes());
    wav.extend(16000_u32.to_le_bytes());
    wav.extend([2, 0, 16, 0]);
    wav.extend(b"data");
    wav.extend(16000_u32.to_le_bytes());
    wav.resize(16044, 0);
    let (url, server) = test_http::serve_once("sample.wav", wav);
    let cancel = Arc::new(StreamIo::new(|_| {}));
    let input = Input::from_source(Source {
        path: &url,
        io: Some(&cancel),
    })
    .unwrap();
    let index = input.tracks().default_audio.unwrap();
    assert_eq!(input.info().0, Some(Duration::from_secs(1)));
    assert!(input.audio_track(index).unwrap().receive().unwrap());
    server.join().unwrap();
}
