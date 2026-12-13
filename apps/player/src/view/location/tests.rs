use super::*;

#[test]
fn file_actions_exclude_streams_and_copy_absolute_paths() {
    let mut view = PlayerView::default();
    let url = crate::media::parse("https://example.test/video.mp4?signature=secret").unwrap();
    view.path = Some(url.clone());
    for op in [Operation::Copy, Operation::Reveal] {
        assert!(!view.run_shortcut(shortcuts::Command::File(op), Duration::ZERO));
        view.file_action(op, url.clone());
    }
    assert!(view.location.pending.is_none());
    assert!(view.take_effect().is_none());
    view.path = Some("a clip.mp4".into());
    assert!(view.run_shortcut(shortcuts::Command::File(Operation::Copy), Duration::ZERO));
    let req = view.take_effect().unwrap();
    assert!(
        matches!(&req.payload, EffectPayload::ClipboardWrite{text} if Path::new(text)==std::path::absolute("a clip.mp4").unwrap())
    );
    view.complete_effect(EffectCompletion {
        id: req.id,
        op: req.payload.op(),
        result: EffectResult::Unit,
    });
    assert!(view.location.copy.is_none());
}

fn finish(view: &mut PlayerView) {
    let start = std::time::Instant::now();
    while view.location.pending.is_some() {
        assert!(start.elapsed() < Duration::from_secs(5));
        view.poll_location();
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn missing_file_reports_error() {
    let dir = tempfile::tempdir().unwrap();
    let mut view = PlayerView::default();
    view.file_action(Operation::Reveal, dir.path().join("deleted.mp4"));
    finish(&mut view);
    assert!(view.load_error.is_some());
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires private test bus"]
fn private_file_manager_reveals_local_selection() {
    assert_eq!(std::env::var("PLICO_TEST_FILE_MANAGER").as_deref(), Ok("1"));
    struct Manager(mpsc::Sender<Vec<String>>);
    #[zbus::interface(name = "org.freedesktop.FileManager1")]
    impl Manager {
        fn show_items(&self, uris: Vec<String>, _startup_id: &str) {
            self.0.send(uris).unwrap();
        }
    }
    let (tx, rx) = mpsc::channel();
    let _bus = zbus::blocking::connection::Builder::session()
        .unwrap()
        .name("org.freedesktop.FileManager1")
        .unwrap()
        .serve_at("/org/freedesktop/FileManager1", Manager(tx))
        .unwrap()
        .build()
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("视频 #50%.mp4");
    std::fs::write(&path, []).unwrap();
    let mut view = PlayerView::default();
    view.path = Some(path.clone());
    assert!(view.run_shortcut(shortcuts::Command::File(Operation::Reveal), Duration::ZERO));
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(5)).unwrap(),
        [url::Url::from_file_path(path.canonicalize().unwrap())
            .unwrap()
            .to_string()]
    );
    finish(&mut view);
    assert_eq!(view.load_error, None);
}
