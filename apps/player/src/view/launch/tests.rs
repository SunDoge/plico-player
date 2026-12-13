use super::*;
use plico::{DropAction, NativeDragEvent, NativeDragOffer, NativeDrop};
use plico_renderer::UiEvent;
use plico_tree::{Size, TreeTester};

fn drop_files(
    app: &mut TreeTester<PlayerView>,
    position: [f64; 2],
    files: &[PathBuf],
    playlist: bool,
) {
    let before = app.find("Search playlist").unwrap().bounds;
    let offer = NativeDragOffer {
        id: 42,
        position: Some(position),
        formats: vec![DropFormat::UriList],
        proposed_action: Some(DropAction::Copy),
    };
    app.source.dispatch(
        &mut app.text,
        UiEvent::NativeDrag(NativeDragEvent::Hover(offer.clone())),
    );
    app.frame();
    assert_eq!(app.has_text("Drop to add to playlist"), playlist);
    assert_eq!(app.find("Search playlist").unwrap().bounds, before);
    let response = app.source.dispatch(
        &mut app.text,
        UiEvent::NativeDrag(NativeDragEvent::RequestDrop(offer)),
    );
    assert_eq!(response.native_drop.unwrap().actions, [DropAction::Copy]);
    let uris = files
        .iter()
        .map(|p| url::Url::from_file_path(p).unwrap().to_string())
        .collect::<Vec<_>>();
    let payload = NativeDrop {
        data: vec![DropData::Uris(uris.into())],
        action: Some(DropAction::Copy),
    };
    app.source.dispatch(
        &mut app.text,
        UiEvent::NativeDrag(NativeDragEvent::Drop {
            id: 42,
            drop: Some(payload),
        }),
    );
    app.frame();
    assert!(!app.has_text("Drop to add to playlist"));
}

#[test]
fn playlist_drop_on_both_sides_and_narrow_view() {
    for (width, left, x) in [(960., false, 825.), (960., true, 130.), (390., false, 180.)] {
        let mut view = PlayerView::default();
        view.list.replace(vec!["/tmp/original.mp4".into()]);
        view.panel = Some(Panel::Playlist);
        view.settings.sidebar_left = left;
        let mut app = TreeTester::with_viewport(view, Size::new(width, 620.));
        app.frame();
        let files = ["/tmp/first clip.mp4".into(), "/tmp/第二集.mkv".into()];
        drop_files(&mut app, [x, 260.], &files, true);
        assert_eq!(&app.view().list.files[1..], &files);
        assert_eq!(app.view().list.current, 0);
        assert_eq!(app.view().input_epoch, 0);
    }
}

#[test]
#[ignore = "tools/test-video.sh supplies a seekable clip"]
fn playlist_external_open_and_native_drop() {
    let path = PathBuf::from(std::env::var_os("PLICO_TEST_RESTART").unwrap());
    let mut view = PlayerView::default();
    let at = Duration::from_secs(3);
    view.list.replace(vec![path.clone()]);
    view.open(path.clone(), Some((at, false)));
    crate::view::tests::wait(&mut view, &mut |s| {
        s.frame.is_some() && s.state == State::Paused && s.position == at
    });
    let epoch = view.input_epoch;
    let request = |append| Request {
        files: vec![path.clone()],
        append,
    };
    view.open_request(request(true));
    view.settings.append_external = true;
    view.open_request(request(false));
    assert_eq!(view.list.files.len(), 3);
    view.panel = Some(Panel::Playlist);
    let mut app = TreeTester::with_viewport(view, Size::new(960., 620.));
    app.frame();
    drop_files(&mut app, [790., 250.], std::slice::from_ref(&path), true);
    assert_eq!(app.view().list.files.len(), 4);
    assert_eq!(app.view().input_epoch, epoch);
    let snapshot = app.view().playback.as_ref().unwrap().snapshot();
    assert_eq!(snapshot.state, State::Paused);
    assert_eq!(snapshot.position, at);
    drop_files(&mut app, [260., 250.], std::slice::from_ref(&path), false);
    assert_eq!(app.view().list.files.len(), 1);
    assert_ne!(app.view().input_epoch, epoch);
    app.view_mut().settings.append_external = false;
    app.view_mut().open_request(request(true));
    assert_eq!(app.view().list.files.len(), 2);
    app.view_mut().open_request(request(false));
    assert_eq!(app.view().list.files.len(), 1);
}
