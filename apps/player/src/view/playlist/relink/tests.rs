use super::super::jobs::await_job;
use super::*;

fn await_failure(view: &mut PlayerView) {
    let start = std::time::Instant::now();
    while view.playback.as_ref().unwrap().snapshot().state != State::Failed {
        view.poll_updates();
        assert!(start.elapsed() < Duration::from_secs(4));
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn moved_folder_repairs_only_missing_local_attachments_for_this_occurrence() {
    let dir = tempfile::tempdir().unwrap();
    let old = dir.path().join("old");
    let new = dir.path().join("new");
    std::fs::create_dir_all(&old).unwrap();
    std::fs::create_dir_all(new.join("Subs")).unwrap();
    for name in ["Subs/manual.srt", "dub.flac", "comments.xml", "keep.srt"] {
        std::fs::write(new.join(name), []).unwrap();
    }
    std::fs::write(old.join("keep.srt"), []).unwrap();
    let movie = old.join("clip.mkv");
    let mut list = Playlist::default();
    list.replace(vec![movie.clone(), movie.clone()]);
    for i in 0..2 {
        list.choose(i);
        list.remember_subtitles(vec![
            Attachment::primary(old.join("Subs/manual.srt")),
            Attachment::primary(old.join("keep.srt")),
            Attachment::primary(old.join("missing.srt")),
        ]);
        list.danmaku.insert(i, old.join("comments.xml"));
        list.audio.insert(
            i,
            Soundtracks {
                files: vec![old.join("dub.flac")],
                delay_ms: 320,
                ..Default::default()
            },
        );
    }
    Relink::snapshot(&mut list, &movie)
        .resolve(&new.join("renamed.mkv"))
        .apply(&mut list);
    assert_eq!(
        list.current_subtitles()[0].file,
        new.join("Subs/manual.srt")
    );
    assert_eq!(list.current_subtitles()[1].file, old.join("keep.srt"));
    assert_eq!(list.current_subtitles()[2].file, old.join("missing.srt"));
    assert_eq!(list.audio[&1].files, [new.join("dub.flac")]);
    assert_eq!(list.audio[&1].delay_ms, 320);
    assert_eq!(list.danmaku[&1], new.join("comments.xml"));
    assert_eq!(list.audio[&0].files, [old.join("dub.flac")]);
    assert_eq!(list.danmaku[&0], old.join("comments.xml"));
    assert_eq!(list.subtitles[&0][0].file, old.join("Subs/manual.srt"));
    let target = new.join("renamed.mkv");
    assert!(replacement(&movie, &target, &old.join("../new/keep.srt")).is_none());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(new.join("Subs"), new.join("alias")).unwrap();
        assert!(replacement(&movie, &target, &old.join("alias/manual.srt")).is_none());
    }
}

#[test]
#[ignore = "tools/test-video.sh generates a seekable MP4"]
fn local_file_recovery_locates_only_the_selected_occurrence() {
    use plico_tree::TreeTester;
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("old.mp4");
    let invalid = dir.path().join("broken.mp4");
    std::fs::write(&invalid, b"not a movie").unwrap();
    let video = PathBuf::from(std::env::var_os("PLICO_TEST_RESTART").unwrap());
    let subtitle = dir.path().join("manual.srt");
    std::fs::write(&subtitle, "1\n00:00:02,000 --> 00:00:05,000\nRelocated\n").unwrap();
    let mut view = PlayerView::default();
    view.list.replace(vec![missing.clone(), missing.clone()]);
    view.list.choose(1);
    view.list
        .remember_subtitles(vec![Attachment::primary(subtitle)]);
    let at = Duration::from_secs(3);
    view.open(missing.clone(), Some((at, false)));
    await_failure(&mut view);
    // Switching to a duplicate path starts another session. Even a
    // successful probe from the previous session must be discarded.
    view.locate_file(video.clone());
    view.list.choose(0);
    view.open(missing.clone(), Some((at, false)));
    await_failure(&mut view);
    await_job(&mut view);
    assert_eq!(view.list.files, [missing.clone(), missing.clone()]);
    view.list.choose(1);
    view.open(missing.clone(), Some((at, false)));
    await_failure(&mut view);
    let mut app = TreeTester::new(view);
    for selection in [None, Some(&invalid), Some(&video)] {
        app.source.request_rebuild();
        app.frame();
        app.click("Locate file…");
        let view = app.view_mut();
        let request = view.take_effect().unwrap();
        assert!(matches!(&request.payload, EffectPayload::DialogOpen(dialog) if !dialog.multiple));
        view.complete_effect(EffectCompletion {
            id: request.id,
            op: request.payload.op(),
            result: EffectResult::DialogPaths(
                selection.map(|p| vec![p.to_str().unwrap().to_owned()]),
            ),
        });
        await_job(view);
        assert_eq!(view.list.current, 1);
        assert_eq!(view.list.files[0], missing);
        if selection != Some(&video) {
            assert_eq!(view.list.files[1], missing);
            assert_eq!(view.load_error.is_some(), selection.is_some());
        }
    }
    let view = app.view_mut();
    crate::view::tests::wait(view, &mut |s| s.frame.is_some() && s.state == State::Paused);
    assert_eq!(view.list.files[1], video);
    let state = view.playback.as_ref().unwrap().snapshot();
    assert_eq!(state.position, at);
    assert_eq!(state.primary.caption.as_deref(), Some("Relocated"));
}

#[test]
#[ignore = "tools/test-video.sh generates a seekable MP4"]
fn local_file_recovery_moved_directory_keeps_timing_and_marks() {
    use crate::view::tests::wait;
    let tmp = tempfile::tempdir().unwrap();
    let old = tmp.path().join("old");
    let new = tmp.path().join("new");
    std::fs::create_dir_all(old.join("Subs")).unwrap();
    let movie = old.join("movie.mp4");
    std::fs::copy(std::env::var_os("PLICO_TEST_RESTART").unwrap(), &movie).unwrap();
    let file = old.join("Subs/manual.srt");
    std::fs::write(&file, "1\n00:00:02,000 --> 00:00:05,000\nMoved\n").unwrap();
    let mut view = PlayerView::with_files(vec![movie.clone()]);
    view.list
        .remember_subtitles(vec![Attachment::primary(file)]);
    let at = Duration::from_secs(3);
    view.open(movie.clone(), Some((at, false)));
    wait(&mut view, &mut |s| {
        s.state == State::Paused && s.primary.caption.is_some()
    });
    assert!(view.add_bookmark(Duration::ZERO));
    let player = view.playback.as_ref().unwrap();
    player.adjust_delay(Lane::Primary, Some(400));
    wait(&mut view, &mut |s| s.primary.timing.delay_ms == 400);
    view.list
        .remember_captions(&view.playback.as_ref().unwrap().snapshot(), [true, false]);
    view.stop();
    std::fs::rename(&old, &new).unwrap();
    view.open(movie, Some((at, false)));
    await_failure(&mut view);
    view.locate_file(new.join("movie.mp4"));
    await_job(&mut view);
    wait(&mut view, &mut |s| {
        s.state == State::Paused && s.frame.is_some()
    });
    let state = view.playback.as_ref().unwrap().snapshot();
    assert_eq!(state.position, at);
    assert_eq!(state.primary.caption.as_deref(), Some("Moved"));
    assert_eq!(state.primary.timing.delay_ms, 400);
    assert_eq!(
        view.list.current_subtitles()[0].file,
        new.join("Subs/manual.srt")
    );
    assert_eq!(&*view.bookmarks.ticks, &[3000]);
}
