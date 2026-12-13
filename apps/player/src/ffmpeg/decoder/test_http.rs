use std::{
    ffi::CString,
    io::{Read, Write},
    net::TcpListener,
    thread,
    time::Duration,
};

// Only the first GET can succeed. Any additional open or range request
// for the same media will fail as soon as the listener is dropped.
pub(super) fn serve_once(name: &'static str, data: Vec<u8>) -> (CString, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = CString::new(format!("http://{}/{name}", listener.local_addr().unwrap())).unwrap();
    let server = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        drop(listener);
        socket
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut request = [0; 4096];
        let mut n = 0;
        while !request[..n].windows(4).any(|v| v == b"\r\n\r\n") {
            let read = socket.read(&mut request[n..]).unwrap();
            assert_ne!(read, 0);
            n += read;
        }
        assert!(request.starts_with(format!("GET /{name} ").as_bytes()));
        write!(
            socket,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            data.len()
        )
        .unwrap();
        socket.write_all(&data).unwrap();
    });
    (url, server)
}
