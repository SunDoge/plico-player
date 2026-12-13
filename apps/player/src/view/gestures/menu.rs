use super::*;

#[derive(Clone, Copy, Hash)]
enum Command {
    Chapters,
    Chapter(Duration),
    FileMenu,
    SleepMenu,
    Sleep(sleep::Mode),
    WindowMenu,
    CaptureMenu,
    AudioMenu,
    VideoMenu,
    SubtitleMenu(Lane),
    Audio(Option<i32>),
    Video(i32),
    Subtitle(Lane, Option<usize>),
    LoadSubtitle(Lane),
    ToggleSubtitle(Lane),
    LoadAudio,
    Bookmarks,
    Jump,
    Toggle,
    Fullscreen,
    AlwaysOnTop,
    Maximize,
    Resize(SizeMode),
    Pip,
    Mute,
    Capture,
    CaptureSubtitles,
    Tracks,
    Info,
    Playlist,
    Open,
    Folder,
    Url,
    Clipboard,
}

impl PlayerView {
    #[component]
    pub(in crate::view) fn media_input(&mut self, ui: &mut Ui<'_>, state: &Snapshot) {
        let files = [
            MenuItem::new(Command::Open, "Open file…"),
            MenuItem::new(Command::Url, "Open URL…"),
            MenuItem::new(Command::Clipboard, "Open from clipboard"),
            MenuItem::new(Command::Folder, "Open folder…"),
        ];
        let size = |mode, label| {
            MenuItem::new(Command::Resize(mode), label)
                .disabled(self.fullscreen || self.pip.active() || state.frame.is_none())
        };
        let window = [
            size(SizeMode::Fit, "Fit window to video"),
            size(SizeMode::Half, "Half video size"),
            size(SizeMode::Actual, "Actual video size"),
            size(SizeMode::Double, "Double video size"),
            MenuItem::separator(),
            MenuItem::new(Command::Maximize, "Maximize / restore").disabled(self.fullscreen),
            MenuItem::new(Command::AlwaysOnTop, "Always on top").checked(self.always_on_top),
            MenuItem::new(Command::Pip, "Picture in picture").disabled(state.frame.is_none()),
        ];
        let capture = [
            MenuItem::new(Command::Capture, "Save frame…"),
            MenuItem::new(Command::CaptureSubtitles, "Save frame with subtitles…")
                .disabled(!state.has_subtitles()),
        ];
        let mut audio = tracks::audio_options(state)
            .map(|(id, name)| {
                MenuItem::new(Command::Audio(id), name)
                    .radio(state.audio == id)
                    .tooltip(name)
            })
            .collect::<Vec<_>>();
        if state.seekable && state.tracks.has_video {
            audio.extend([
                MenuItem::separator(),
                MenuItem::new(Command::LoadAudio, "Load audio…"),
            ]);
        }
        let video: Vec<_> = state
            .tracks
            .videos
            .iter()
            .map(|v| {
                MenuItem::new(Command::Video(v.index), &v.label)
                    .radio(state.tracks.video_index == Some(v.index))
                    .tooltip(&v.label)
            })
            .collect();
        let primary = subtitles(state, Lane::Primary, self.visibility.shows(Lane::Primary));
        let secondary = subtitles(
            state,
            Lane::Secondary,
            self.visibility.shows(Lane::Secondary),
        );
        let current = state.tracks.chapter_at(state.position);
        let chapters = state
            .tracks
            .chapters
            .iter()
            .enumerate()
            .map(|(i, chapter)| {
                MenuItem::new(Command::Chapter(chapter.start), &chapter.title)
                    .radio(current == Some(i))
                    .tooltip(&chapter.title)
            })
            .collect::<Vec<_>>();
        let timers = sleep::OPTIONS
            .iter()
            .map(|&(mode, label)| {
                MenuItem::new(Command::Sleep(mode), label).radio(mode == self.sleep.mode)
            })
            .collect::<Vec<_>>();
        let mut items = Vec::with_capacity(21);
        items.extend([
            MenuItem::new(
                Command::Toggle,
                if state.wants_playback {
                    "Pause"
                } else {
                    "Play"
                },
            ),
            MenuItem::new(
                Command::Fullscreen,
                if self.fullscreen {
                    "Exit fullscreen"
                } else {
                    "Fullscreen"
                },
            ),
            MenuItem::submenu(Command::WindowMenu, "Window", &window),
            MenuItem::submenu(Command::SleepMenu, "Sleep timer", &timers),
            MenuItem::new(Command::Mute, self.settings.volume.mute_label()),
            MenuItem::separator(),
        ]);
        if state.seekable && video.len() > 1 {
            items.push(MenuItem::submenu(Command::VideoMenu, "Video track", &video));
        }
        items.extend([
            MenuItem::submenu(Command::AudioMenu, "Audio track", &audio).disabled(audio.is_empty()),
            MenuItem::submenu(Command::SubtitleMenu(Lane::Primary), "Subtitles", &primary),
        ]);
        if state.tracks.has_video {
            items.push(MenuItem::submenu(
                Command::SubtitleMenu(Lane::Secondary),
                "Secondary subtitles",
                &secondary,
            ));
        }
        if !chapters.is_empty() {
            items.push(
                MenuItem::submenu(Command::Chapters, "Chapters", &chapters)
                    .disabled(!state.seekable),
            );
        }
        items.extend([
            MenuItem::new(Command::Tracks, "Tracks and subtitles"),
            MenuItem::separator(),
            MenuItem::new(Command::Jump, "Jump to time…").disabled(!jump::available(state)),
            MenuItem::new(Command::Bookmarks, "Bookmarks")
                .disabled(!self.bookmarks.available(state)),
            MenuItem::submenu(Command::CaptureMenu, "Screenshot", &capture)
                .disabled(state.frame.is_none()),
            MenuItem::new(Command::Info, "Media information"),
            MenuItem::separator(),
            MenuItem::new(Command::Playlist, "Playlist"),
            MenuItem::submenu(Command::FileMenu, "Open", &files),
        ]);
        let (_, command) = context_menu("Playback").width(248.).focusable(false).show(
            ui,
            column().absolute(0., 0.).size_full(),
            &items,
            |ui| self.gestures(ui, self.floating_controls(state), state),
        );
        if let Some(command) = command {
            self.pending = Some(match command {
                Command::Chapter(position) => Action::Seek {
                    position,
                    now: ui.now(),
                },
                Command::Sleep(mode) => Action::Sleep(mode),
                Command::Chapters
                | Command::SleepMenu
                | Command::FileMenu
                | Command::WindowMenu
                | Command::CaptureMenu
                | Command::AudioMenu
                | Command::VideoMenu
                | Command::SubtitleMenu(_) => return,
                Command::Audio(id) => Action::Audio(id),
                Command::Video(id) => Action::VideoTrack(id),
                Command::Subtitle(lane, id) => Action::Subtitle(lane, id),
                Command::ToggleSubtitle(lane) => {
                    let mut next = self.visibility;
                    next.toggle(lane);
                    Action::Visibility(next)
                }
                Command::LoadAudio => Action::Choose(Picker::Audio),
                Command::LoadSubtitle(lane) => Action::Choose(Picker::Subtitle(lane)),
                Command::Jump => Action::Jump,
                Command::Toggle => Action::Toggle,
                Command::Pip => Action::Pip,
                Command::Fullscreen => Action::Fullscreen,
                Command::AlwaysOnTop => Action::AlwaysOnTop,
                Command::Resize(mode) => Action::Resize(mode),
                Command::Maximize => Action::Maximize,
                Command::Mute => Action::Mute,
                Command::Bookmarks => Action::Panel(Panel::Bookmarks),
                Command::Tracks => Action::Panel(Panel::Tracks),
                Command::Capture => Action::Capture,
                Command::CaptureSubtitles => Action::CaptureSubtitles,
                Command::Info => Action::Panel(Panel::Info),
                Command::Playlist => Action::Panel(Panel::Playlist),
                Command::Open => Action::Choose(Picker::Open),
                Command::Clipboard => Action::Choose(Picker::Clipboard),
                Command::Url => Action::Url,
                Command::Folder => Action::Choose(Picker::Folder),
            });
        }
    }
}

fn subtitles(state: &Snapshot, lane: Lane, visible: bool) -> Vec<MenuItem<'_, Command>> {
    let selected = state.subtitle(lane).track;
    tracks::subtitle_options(state, lane)
        .map(|(id, name)| {
            MenuItem::new(Command::Subtitle(lane, id), name)
                .radio(id == selected)
                .tooltip(name)
        })
        .chain([
            MenuItem::separator(),
            MenuItem::new(Command::ToggleSubtitle(lane), "Show this subtitle track")
                .checked(visible && selected.is_some())
                .disabled(selected.is_none()),
            MenuItem::new(Command::LoadSubtitle(lane), "Load subtitles…"),
        ])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use plico_tree::TreeTester;
    use std::{path::Path, sync::Arc};

    #[derive(Default)]
    struct Menu(PlayerView, Snapshot);

    impl TreeView for Menu {
        #[component]
        fn show(&mut self, ui: &mut Ui<'_>) {
            column()
                .size_full()
                .show(ui, |ui| self.0.media_input(ui, &self.1));
        }
    }

    fn open(app: &mut TreeTester<Menu>, title: &str) {
        app.source.dispatch(
            &mut app.text,
            UiEvent::Pointer(PointerEvent {
                phase: PointerPhase::Down,
                position: Point { x: 80., y: 80. },
                button: Some(PointerButton::Secondary),
                buttons: 2,
                modifiers: Modifiers::empty(),
                properties: Default::default(),
            }),
        );
        app.frame();
        app.advance(Duration::from_millis(300));
        app.click(title);
        app.advance(Duration::from_millis(300));
    }

    #[test]
    fn timer_menu_selects_duration_and_stop_at_end() {
        for (mode, label) in sleep::OPTIONS {
            let mut app = TreeTester::new(Menu::default());
            open(&mut app, "Sleep timer");
            app.click(label);
            assert!(matches!(app.view().0.pending, Some(Action::Sleep(m)) if m == *mode));
        }
    }

    #[test]
    fn right_click_hides_only_the_translation() {
        let mut menu = Menu::default();
        let tracks = Arc::make_mut(&mut menu.1.tracks);
        tracks.has_video = true;
        menu.1.primary.track = Some(tracks.attach(Path::new("original.srt")).unwrap());
        menu.1.secondary.track = Some(tracks.attach(Path::new("translation.srt")).unwrap());
        let mut app = TreeTester::new(menu);
        open(&mut app, "Secondary subtitles");
        app.click("Show this subtitle track");
        assert!(
            matches!(app.view().0.pending, Some(Action::Visibility(next)) if next.shows(Lane::Primary) && !next.shows(Lane::Secondary))
        );
    }

    #[test]
    fn right_click_switches_lanes_without_showing_the_sidebar() {
        for (title, lane, excluded) in [
            ("Subtitles", Lane::Primary, "translation.srt"),
            ("Secondary subtitles", Lane::Secondary, "original.srt"),
        ] {
            let mut menu = Menu::default();
            let tracks = Arc::make_mut(&mut menu.1.tracks);
            tracks.has_video = true;
            menu.1.primary.track = Some(tracks.attach(Path::new("original.srt")).unwrap());
            menu.1.secondary.track = Some(tracks.attach(Path::new("translation.srt")).unwrap());
            let next = tracks.attach(Path::new("alternate.srt")).unwrap();
            let mut app = TreeTester::new(menu);
            open(&mut app, title);
            assert!(app.find(excluded).is_none());
            app.click("alternate.srt");
            assert!(
                matches!(app.view().0.pending, Some(Action::Subtitle(l, Some(i))) if l == lane && i == next)
            );
            assert!(app.view().0.panel.is_none());
        }
    }

    fn from_fixture(var: &str) -> TreeTester<Menu> {
        let path = std::env::var_os(var).unwrap();
        let name = std::ffi::CString::new(path.as_encoded_bytes()).unwrap();
        let mut menu = Menu::default();
        menu.1.tracks = Arc::new(crate::ffmpeg::Input::open(&name).unwrap().tracks());
        menu.1.seekable = true;
        TreeTester::new(menu)
    }

    #[test]
    #[ignore = "run tools/test-tracks.sh"]
    fn media_tracks_audio_and_chapter_context_commands() {
        let mut app = from_fixture("PLICO_TEST_TRACKS");
        open(&mut app, "Audio track");
        let track = &app.view().1.tracks.audio[1];
        let (index, label) = (track.index, track.label.clone());
        app.click(&label);
        assert!(matches!(app.view().0.pending, Some(Action::Audio(Some(i))) if i == index));
        let mut app = from_fixture("PLICO_TEST_TRACKS");
        open(&mut app, "Chapters");
        app.click("Main");
        assert!(
            matches!(app.view().0.pending, Some(Action::Seek{position,..}) if position == Duration::from_secs(5))
        );
    }

    #[test]
    #[ignore = "run tools/test-angles.sh"]
    fn video_angle_context_command() {
        let mut app = from_fixture("PLICO_TEST_ANGLES");
        open(&mut app, "Video track");
        let label = app.view().1.tracks.videos[1].label.clone();
        app.click(&label);
        assert!(matches!(app.view().0.pending, Some(Action::VideoTrack(1))));
    }
}
