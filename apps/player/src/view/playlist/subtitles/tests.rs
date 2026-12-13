use super::*;

fn paths(names: &[&str]) -> Vec<PathBuf> {
    names.iter().map(PathBuf::from).collect()
}

#[test]
fn matching_requires_unique_titles_and_respects_exact_stems() {
    let mut list = Playlist::default();
    list.replace(paths(&[
        "a/E01.mkv",
        "b/E01.mp4",
        "b/E01.en.mp4",
        "E010.webm",
    ]));
    let skipped = list.pair_sidecars(
        0,
        paths(&[
            "a/E01.zh-Hans.srt",
            "b/E01.srt",
            "subs/E01.en.forced.srt",
            "subs/E010.SRT",
            "subs/E01.srt",
            "E01.E02.vtt",
            "other.ass",
        ]),
    );
    assert_eq!(skipped, 3);
    for (i, file) in [
        "a/E01.zh-Hans.srt",
        "b/E01.srt",
        "subs/E01.en.forced.srt",
        "subs/E010.SRT",
    ]
    .iter()
    .enumerate()
    {
        list.choose(i);
        assert_eq!(
            list.current_subtitles(),
            &[Attachment::primary(absolute(file.into()))]
        );
    }
}

#[test]
fn explicit_tracks_follow_duplicate_queue_occurrences() {
    let mut view = PlayerView::with_files(paths(&["episode.mkv"]));
    view.install_files(paths(&["episode.mkv", "alternate.srt"]).into(), true);
    assert!(view.list.current_subtitles().is_empty());
    view.list.choose(1);
    view.edit_queue(1, Edit::Up);
    view.list.arrange(Arrange::Reverse);
    assert_eq!(
        view.list.current_subtitles(),
        &[Attachment::primary(absolute("alternate.srt".into()))]
    );
    view.list.arrange(Arrange::Deduplicate);
    assert_eq!(
        view.list.current_subtitles(),
        &[Attachment::primary(absolute("alternate.srt".into()))]
    );
    view.install_files(paths(&["film.mp4", "film.ass"]).into(), true);
    view.edit_queue(0, Edit::Keep);
    assert_eq!(view.list.subtitles.len(), 1);
    view.list.replace(paths(&["episode.mkv"]));
    assert!(view.list.current_subtitles().is_empty());
}

#[test]
#[ignore = "tools/test-tracks.sh supplies a silent video"]
fn mixed_sidecar_batch_preserves_paused_video_and_pairs_each_episode() {
    let root =
        PathBuf::from(std::env::var_os("PLICO_TEST_TRACKS").unwrap()).with_file_name("batch");
    let subs = root.join("translations");
    std::fs::create_dir_all(&subs).unwrap();
    let video = |n| root.join(format!("Episode.{n}.mkv"));
    let subtitle = |n| subs.join(format!("Episode.{n}.zh-Hans.srt"));
    for i in 1..=3 {
        std::fs::copy(root.with_file_name("silent.mkv"), video(i)).unwrap();
        std::fs::write(
            subtitle(i),
            format!("1\n00:00:00,000 --> 00:00:14,000\nEpisode {i}\n"),
        )
        .unwrap();
    }
    let mut view = PlayerView::default();
    view.settings.auto_subtitles = false;
    view.apply(Action::Open(vec![
        subtitle(2),
        video(1),
        video(2),
        subtitle(1),
    ]));
    let paused = |view: &mut PlayerView, expected: &str| {
        view.apply(Action::Toggle);
        let target = Duration::from_secs(5);
        view.playback.as_ref().unwrap().seek(target);
        let start = std::time::Instant::now();
        loop {
            view.poll_updates();
            let state = view.playback.as_ref().unwrap().snapshot();
            if state.state == State::Paused
                && state.position == target
                && state.frame.is_some()
                && state.primary.caption.as_deref() == Some(expected)
            {
                assert_eq!(state.tracks.subtitles.len(), 2);
                return state.position;
            }
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "{:?} {:?} {:?}",
                state.state,
                state.primary.caption,
                state.error
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    paused(&mut view, "Episode 1");
    view.apply(Action::Skip(true));
    paused(&mut view, "Episode 2");
    view.apply(Action::Skip(false));
    let position = paused(&mut view, "Episode 1");
    view.accept_files(vec![video(3), subtitle(3)], true);
    view.apply(Action::Arrange(Arrange::Reverse));
    assert_eq!(view.list.current, 2);
    view.edit_queue(1, Edit::Remove);
    assert_eq!(view.list.current, 1);
    let snapshot = view.playback.as_ref().unwrap().snapshot();
    assert_eq!(snapshot.position, position);
    assert_eq!(snapshot.state, State::Paused);
    assert_eq!(snapshot.primary.caption.as_deref(), Some("Episode 1"));
    view.apply(Action::Skip(false));
    paused(&mut view, "Episode 3");
    view.apply(Action::Skip(true));
    paused(&mut view, "Episode 1");
}

#[test]
fn portable_playlist_keeps_repeated_items_distinct_and_skips_missing_subtitles() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("original");
    std::fs::create_dir_all(dir.join("subs")).unwrap();
    for name in [
        "movie.mkv",
        "subs/第一集.srt",
        "subs/#two.vtt",
        "second.ass",
    ] {
        std::fs::write(dir.join(name), []).unwrap();
    }
    let mut list = Playlist::default();
    list.replace(vec![dir.join("movie.mkv"); 2]);
    list.remember_subtitles(vec![
        Attachment::primary(dir.join("subs/第一集.srt")),
        Attachment {
            lane: Lane::Secondary,
            file: dir.join("second.ass"),
        },
    ]);
    list.choose(1);
    list.remember_subtitles(vec![Attachment::primary(dir.join("subs/#two.vtt"))]);
    let path = dir.join("queue.m3u8");
    files::save(&path, &list.snapshot()).unwrap();
    let output = std::fs::read_to_string(&path).unwrap();
    assert_eq!(
        output,
        "#EXTM3U\n#PLICO-SUBTITLE:subs/第一集.srt\n#PLICO-SECONDARY-SUBTITLE:second.ass\nmovie.mkv\n#PLICO-SUBTITLE:subs/#two.vtt\nmovie.mkv\n"
    );
    let moved = temp.path().join("moved");
    std::fs::rename(dir, &moved).unwrap();
    let saved = moved.join("queue.m3u8");
    let batch = files::expand(vec![moved.join("movie.mkv"), saved.clone(), saved.clone()]).unwrap();
    let mut view = PlayerView::with_files(paths(&["old.mp4"]));
    view.install_files(batch, true);
    assert!(view.list.current_subtitles().is_empty());
    assert_eq!(view.list.files.len(), 6);
    for index in [2, 4] {
        view.list.choose(index);
        assert_eq!(
            view.list.current_subtitles(),
            &[
                Attachment::primary(moved.join("subs/第一集.srt")),
                Attachment {
                    lane: Lane::Secondary,
                    file: moved.join("second.ass")
                }
            ]
        );
        view.list.choose(index + 1);
        assert_eq!(
            view.list.current_subtitles(),
            &[Attachment::primary(moved.join("subs/#two.vtt"))]
        );
    }
    std::fs::remove_file(moved.join("second.ass")).unwrap();
    let batch = files::expand(vec![saved]).unwrap();
    assert_eq!(batch.missing, 1);
    view.install_files(batch, true);
    assert_eq!(view.list.files.len(), 8);
    assert!(view.load_error.as_ref().unwrap().contains("Skipped 1"));
    view.list.choose(6);
    assert_eq!(
        view.list.current_subtitles(),
        &[Attachment::primary(moved.join("subs/第一集.srt"))]
    );
}

#[test]
fn subtitle_metadata_rejects_links_unsupported_files_and_orphan_tags() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("intro.mp4"), []).unwrap();
    let list = root.path().join("bad.m3u");
    for name in [
        "https://example.test/t.srt",
        "//server/share/t.ass",
        r"\\host\t.srt",
        "thing.exe",
        "file://server/s.srt",
    ] {
        std::fs::write(&list, format!("#PLICO-SUBTITLE:{name}\nintro.mp4\n")).unwrap();
        assert!(files::expand(vec![list.clone()]).is_err());
    }
    std::fs::write(&list, "intro.mp4\n#PLICO-SECONDARY-SUBTITLE:missing.srt").unwrap();
    assert!(files::expand(vec![list]).is_err());
}

#[test]
#[ignore = "tools/test-tracks.sh supplies a silent video"]
fn mixed_sidecar_batch_restores_both_lanes() {
    let root =
        PathBuf::from(std::env::var_os("PLICO_TEST_TRACKS").unwrap()).with_file_name("manual");
    std::fs::create_dir_all(&root).unwrap();
    let movie = root.join("Movie.mkv");
    std::fs::copy(root.with_file_name("silent.mkv"), &movie).unwrap();
    let translation = root.join("translation.srt");
    let original = root.join("Movie.en.srt");
    for (file, text) in [(&translation, "Translation"), (&original, "Original")] {
        std::fs::write(file, format!("1\n00:00:00,000 --> 00:00:14,000\n{text}\n")).unwrap();
    }
    let mut view = PlayerView::default();
    view.settings.auto_subtitles = false;
    view.apply(Action::Open(vec![movie]));
    view.apply(Action::Toggle);
    let wait = |view: &mut PlayerView, ready: fn(&Snapshot) -> bool| {
        let started = std::time::Instant::now();
        loop {
            view.poll_updates();
            if let Some(player) = &view.playback {
                let state = player.snapshot();
                if state.frame.is_some() && ready(&state) {
                    break;
                }
            }
            assert!(
                started.elapsed() < Duration::from_secs(6),
                "{:?}",
                view.load_error
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    wait(&mut view, |s| s.state == State::Paused);
    view.apply(Action::Open(vec![root.join("absent.srt")]));
    wait(&mut view, |s| s.error.is_some());
    assert!(view.list.current_subtitles().is_empty());
    view.apply(Action::Open(vec![translation]));
    view.playback
        .as_ref()
        .unwrap()
        .attach(Lane::Secondary, original);
    let both = |s: &Snapshot| {
        s.primary.caption.as_deref() == Some("Translation")
            && s.secondary.caption.as_deref() == Some("Original")
    };
    wait(&mut view, both);
    assert_eq!(view.list.current_subtitles().len(), 2);
    let path = root.join("queue.m3u8");
    view.choose_file(Picker::SaveList);
    let request = view.take_effect().unwrap();
    view.complete_effect(EffectCompletion {
        id: request.id,
        op: request.payload.op(),
        result: EffectResult::DialogPaths(Some(vec![path.to_string_lossy().into_owned()])),
    });
    let start = std::time::Instant::now();
    while view.queue_task.is_some() {
        view.poll_updates();
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(view.load_error.is_none());
    drop(view);
    let mut restored = PlayerView::default();
    restored.apply(Action::Open(vec![path]));
    wait(&mut restored, both);
    assert_eq!(restored.list.current_subtitles().len(), 2);
}

#[test]
fn mixed_xml_and_subtitles_follow_their_occurrences_and_m3u_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let paths: Vec<_> = [
        "E02.danmaku.XML",
        "E01.mp4",
        "E02.zh.srt",
        "E02.mkv",
        "E01.xml",
        "unmatched.xml",
    ]
    .map(|name| root.join(name))
    .into();
    for path in &paths {
        std::fs::write(path, []).unwrap();
    }
    let mut view = PlayerView::with_files(vec![root.join("E01.mp4")]);
    view.install_files(paths.into(), true);
    assert_eq!(view.list.files.len(), 3);
    assert!(view.load_error.as_ref().unwrap().contains("Skipped 1"));
    assert_eq!(view.list.danmaku[&1], root.join("E01.xml"));
    assert_eq!(view.list.danmaku[&2], root.join("E02.danmaku.XML"));
    view.list.arrange(Arrange::Reverse);
    assert_eq!(view.list.danmaku[&0], root.join("E02.danmaku.XML"));
    assert_eq!(view.list.subtitles[&0][0].file, root.join("E02.zh.srt"));
    assert!(!view.list.danmaku.contains_key(&2));
    let playlist = root.join("saved.m3u8");
    files::save(&playlist, &view.list.snapshot()).unwrap();
    assert!(
        std::fs::read_to_string(&playlist)
            .unwrap()
            .contains("#PLICO-DANMAKU:E01.xml\n")
    );
    let restored = files::expand(vec![playlist.clone()]).unwrap();
    assert_eq!(restored.danmaku, view.list.danmaku);
    std::fs::remove_file(root.join("E01.xml")).unwrap();
    let restored = files::expand(vec![playlist]).unwrap();
    assert_eq!(restored.missing, 1);
    assert_eq!(restored.danmaku.len(), 1);
}

#[test]
fn reject_invalid_danmaku_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("bad.m3u");
    std::fs::write(dir.path().join("v.mp4"), []).unwrap();
    for data in [
        "#PLICO-DANMAKU:https://example.org/x.xml\nv.mp4",
        "#PLICO-DANMAKU:other.srt\nv.mp4",
        "#PLICO-DANMAKU:a.xml\n#PLICO-DANMAKU:b.xml\nv.mp4",
        "v.mp4\n#PLICO-DANMAKU:a.xml",
        "#PLICO-DANMAKU:a.xml\nhttps://example.org/v.mp4",
    ] {
        std::fs::write(&file, data).unwrap();
        assert!(files::expand(vec![file.clone()]).is_err(), "{data}");
    }
}
