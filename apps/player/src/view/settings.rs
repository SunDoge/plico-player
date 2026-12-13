use super::*;
use crate::language::{Language, Languages};
use crate::playback::KeepAwake;
use crate::preferences::Writer;
use plico_platform::{
    app_dirs::{AppDirectories, AppDirectoryConfig},
    preferences::Preferences,
};

const KEY: &str = "playback-v1";
const HOLD_SPEEDS: [(Option<Speed>, &str); 5] = [
    (None, "Off"),
    (Some(Speed::FASTER), "1.5×"),
    (Some(Speed::DOUBLE), "2×"),
    (Some(Speed::TRIPLE), "3×"),
    (Some(Speed::MAX), "4×"),
];
const STEPS: [(u8, &str); 5] = [
    (1, "1 second"),
    (5, "5 seconds"),
    (10, "10 seconds"),
    (30, "30 seconds"),
    (60, "1 minute"),
];

#[derive(Clone, Copy, Default, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) enum AfterFile {
    #[default]
    PlayNext,
    PauseNext,
    Stop,
}

#[derive(Clone, Copy, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct Settings {
    pub mix: crate::audio::Mix,
    pub equalizer: crate::audio::Equalizer,
    pub volume: controls::Volume,
    pub speed: Speed,
    pub hold_speed: Option<Speed>,
    pub screenshot_format: capture::Format,
    pub caption_style: tracks::Styles,
    pub single_click: gestures::ClickAction,
    pub double_click: gestures::ClickAction,
    pub vertical_wheel: gestures::WheelAction,
    pub horizontal_wheel: gestures::WheelAction,
    pub seek_seconds: u8,
    pub clock_mode: controls::ClockMode,
    pub on_open: sizing::OnOpen,
    pub sidebar_left: bool,
    pub sidebar_width: u16,
    pub resume: bool,
    pub restore_playlist: bool,
    pub auto_series: bool,
    pub append_external: bool,
    pub after_file: AfterFile,
    pub skip_unreadable: bool,
    pub auto_hide_controls: bool,
    pub network_previews: bool,
    pub glass_controls: bool,
    pub pause_on_open: bool,
    pub pause_when_hidden: bool,
    pub hardware_decode: bool,
    pub keep_awake: KeepAwake,
    pub auto_subtitles: bool,
    pub auto_danmaku: bool,
    pub danmaku_opacity: u8,
    pub watch_subtitles: bool,
    pub languages: Languages,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            mix: Default::default(),
            equalizer: Default::default(),
            volume: controls::Volume::default(),
            speed: Speed::NORMAL,
            hold_speed: Some(Speed::DOUBLE),
            screenshot_format: capture::Format::default(),
            caption_style: tracks::Styles::default(),
            single_click: gestures::ClickAction::Toggle,
            double_click: gestures::ClickAction::Fullscreen,
            vertical_wheel: gestures::WheelAction::Volume,
            horizontal_wheel: gestures::WheelAction::Seek,
            seek_seconds: 5,
            clock_mode: Default::default(),
            on_open: sizing::OnOpen::Keep,
            sidebar_left: false,
            sidebar_width: sidebar::DEFAULT_WIDTH,
            resume: true,
            restore_playlist: false,
            auto_series: false,
            append_external: false,
            after_file: AfterFile::default(),
            skip_unreadable: false,
            auto_hide_controls: true,
            network_previews: false,
            glass_controls: true,
            pause_on_open: false,
            pause_when_hidden: false,
            hardware_decode: true,
            keep_awake: KeepAwake::Playing,
            auto_subtitles: true,
            auto_danmaku: false,
            danmaku_opacity: danmaku::DEFAULT_OPACITY,
            watch_subtitles: false,
            languages: Languages::default(),
        }
    }
}

impl Settings {
    fn load(store: &Preferences) -> Self {
        let mut settings: Self = store.get(KEY).unwrap_or_default();
        settings.volume = settings.volume.validated();
        settings.mix = settings.mix.validated();
        settings.equalizer = settings.equalizer.validated();
        let defaults = Self::default();
        if !(10..=100).contains(&settings.danmaku_opacity) {
            settings.danmaku_opacity = defaults.danmaku_opacity;
        }
        settings.sidebar_width = settings
            .sidebar_width
            .clamp(sidebar::DEFAULT_WIDTH, sidebar::MAX_WIDTH);
        if matches!(
            settings.languages.audio,
            Language::Simplified | Language::Traditional
        ) {
            settings.languages.audio = Language::Chinese;
        }
        if settings.languages.secondary == Some(Language::Automatic) {
            settings.languages.secondary = None;
        }
        if !STEPS.iter().any(|s| s.0 == settings.seek_seconds) {
            settings.seek_seconds = defaults.seek_seconds;
        }
        if !HOLD_SPEEDS.iter().any(|s| s.0 == settings.hold_speed) {
            settings.hold_speed = defaults.hold_speed;
        }
        let styles = &mut settings.caption_style;
        for style in std::iter::once(&mut styles.primary).chain(styles.secondary.iter_mut()) {
            if !tracks::SIZES.iter().any(|s| s.0 == style.scale) {
                style.scale = tracks::Style::default().scale;
            }
            if !tracks::POSITIONS.iter().any(|s| s.0 == style.lift) {
                style.lift = 0;
            }
        }
        settings
    }
}

impl PlayerView {
    pub(crate) fn with_preferences(self) -> Self {
        match AppDirectories::resolve(
            &AppDirectoryConfig::new("dev", "SunDoge", "Plico Player"),
            ".",
        ) {
            Some(dirs) => self.with_store(Preferences::new(&dirs)),
            None => self,
        }
    }

    pub(super) fn with_store(mut self, store: Preferences) -> Self {
        self.output = self.outputs.load_startup(&store);
        self.settings = Settings::load(&store);
        self.capture.folder = store
            .get::<PathBuf>(capture::FOLDER_KEY)
            .filter(|p| p.is_absolute());
        self.danmaku.display.opacity = self.settings.danmaku_opacity;
        self.eq_presets = equalizer::Presets::load(store.clone());
        self.keymap = shortcuts::Keymap::load(&store);
        self.key_store = Some(store.clone());
        self.bookmarks = bookmarks::Bookmarks::from_store(store.clone());
        self.history = crate::history::History::from_store(store.clone());
        self.initial_open |= self.settings.restore_playlist && self.history.enabled();
        self.preferences = Writer::new(store, KEY, Duration::from_millis(250));
        self
    }
}

#[component]
fn subtitle_language(
    ui: &mut Ui<'_>,
    label: &str,
    value: &mut Option<Language>,
    lane: Lane,
    width: f32,
) {
    let choices = std::iter::once(SelectOption::new(0, None, "Off"))
        .chain(
            Language::OPTIONS
                .iter()
                .enumerate()
                .filter(|(_, item)| lane == Lane::Primary || item.0 != Language::Automatic)
                .map(|(i, &(language, name))| SelectOption::new(i + 1, Some(language), name)),
        )
        .collect::<Vec<_>>();
    text(match lane {
        Lane::Primary => "Preferred subtitle language",
        Lane::Secondary => "Preferred secondary language",
    })
    .color(Color::Muted)
    .show(ui);
    select(label, value, &choices).width(width).show(ui);
}

#[derive(Clone, Copy, Default, Eq, PartialEq, Hash)]
enum Section {
    #[default]
    Playback,
    Window,
    Mouse,
    Playlist,
    Languages,
    Subtitles,
    Screenshots,
}

const SECTIONS: &[(Section, &str)] = &[
    (Section::Playback, "Playback"),
    (Section::Window, "Window & video"),
    (Section::Mouse, "Mouse & trackpad"),
    (Section::Playlist, "Playlist"),
    (Section::Languages, "Languages"),
    (Section::Subtitles, "Subtitles"),
    (Section::Screenshots, "Screenshots"),
];

#[component]
pub(super) fn panel(
    ui: &mut Ui<'_>,
    mut settings: Settings,
    timer: &sleep::Timer,
    folder: Option<&std::path::Path>,
    width: f32,
) -> Option<Action> {
    let before = settings;
    let mut help = false;
    let mut capture_action = None;
    let mut mode = timer.mode;
    let field = width - 16.;
    column().width(width).height_full().gap(8.).show(ui, |ui| {
        ui.local(Section::default, |section, ui| {
            column()
                .width_full()
                .padding_x(sidebar::FOCUS_SPACE)
                .gap(6.)
                .show(ui, |ui| {
                    row().width_full().align(Align::Center).show(ui, |ui| {
                        text("Settings").weight(600).grow(1.).show(ui);
                        help = button("Shortcuts · F1")
                            .ghost()
                            .height(24.)
                            .padding_y(0.)
                            .show(ui)
                            .clicked();
                    });
                    choice(ui, "Settings section", section, SECTIONS, field);
                });
            sidebar::scroller()
                .key(*section)
                .width(width)
                .height(0.)
                .grow(1.)
                .show(ui, |ui| {
                    column()
                        .width(field)
                        .gap(10.)
                        .show(ui, |ui| match *section {
                            Section::Playback => {
                                playback(ui, &mut settings, field, timer, &mut mode)
                            }
                            Section::Window => window(ui, &mut settings, field),
                            Section::Mouse => mouse(ui, &mut settings, field),
                            Section::Playlist => playlist(ui, &mut settings, field),
                            Section::Languages => languages(ui, &mut settings, field),
                            Section::Subtitles => subtitles(ui, &mut settings, field),
                            Section::Screenshots => {
                                capture_action = screenshots(ui, &mut settings, field, folder)
                            }
                        });
                });
        });
    });
    if capture_action.is_some() {
        capture_action
    } else if mode != timer.mode {
        Some(Action::Sleep(mode))
    } else if help {
        Some(Action::Shortcuts)
    } else {
        (before != settings).then_some(Action::Settings(settings))
    }
}

#[component]
fn playback(
    ui: &mut Ui<'_>,
    settings: &mut Settings,
    field: f32,
    timer: &sleep::Timer,
    mode: &mut sleep::Mode,
) {
    checkbox("Pause on open", &mut settings.pause_on_open).show(ui);
    checkbox("Pause video when hidden", &mut settings.pause_when_hidden).show(ui);
    text("Maximum volume").color(Color::Muted).show(ui);
    let mut limit = settings.volume.limit();
    if choice(
        ui,
        "Volume limit",
        &mut limit,
        &controls::Volume::LIMITS,
        field,
    ) {
        settings.volume.set_limit(limit);
    }
    if limit > 100 {
        text("Above 100%, loud passages may distort.")
            .font_size(12.)
            .color(Color::Muted)
            .wrap(true)
            .show(ui);
    }
    text("Arrow key seek interval").color(Color::Muted).show(ui);
    choice(
        ui,
        "Seek interval",
        &mut settings.seek_seconds,
        &STEPS,
        field,
    );
    if let Some(left) = timer.remaining() {
        fmt!("Sleep timer · {} left", clock_text(left))
            .color(Color::Muted)
            .show(ui);
        ui.request_rebuild_at(ui.now() + Duration::from_secs(1));
    } else {
        text("Sleep timer").color(Color::Muted).show(ui);
    }
    choice(ui, "Sleep timer", mode, sleep::OPTIONS, field);
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        text("Prevent idle sleep").color(Color::Muted).show(ui);
        choice(
            ui,
            "Sleep policy",
            &mut settings.keep_awake,
            &[
                (KeepAwake::Playing, "During playback"),
                (KeepAwake::Video, "Video only"),
                (KeepAwake::Never, "Never"),
            ],
            field,
        );
    }
    text("Playback clock").color(Color::Muted).show(ui);
    choice(
        ui,
        "Playback clock",
        &mut settings.clock_mode,
        &controls::ClockMode::OPTIONS,
        field,
    );
    if button("Reset playback settings")
        .ghost()
        .disabled(*settings == Settings::default())
        .show(ui)
        .clicked()
    {
        *settings = Settings::default();
    }
    text("Reset includes volume, mute, speed and EQ. History is unchanged.")
        .wrap(true)
        .font_size(12.)
        .color(Color::Muted)
        .show(ui);
}

#[component]
fn window(ui: &mut Ui<'_>, settings: &mut Settings, field: f32) {
    text("When opening a video").color(Color::Muted).show(ui);
    choice(
        ui,
        "Video window",
        &mut settings.on_open,
        &sizing::OnOpen::OPTIONS,
        field,
    );
    checkbox("Auto-hide video controls", &mut settings.auto_hide_controls).show(ui);
    checkbox("Network timeline previews", &mut settings.network_previews).show(ui);
    text("Uses extra data for seekable MP4 and MKV streams.")
        .font_size(12.)
        .color(Color::Muted)
        .wrap(true)
        .show(ui);
    checkbox("Sidebar on left", &mut settings.sidebar_left).show(ui);
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    checkbox("Hardware video decoding", &mut settings.hardware_decode).show(ui);
    checkbox("Glass controls", &mut settings.glass_controls).show(ui);
}

#[component]
fn mouse(ui: &mut Ui<'_>, settings: &mut Settings, field: f32) {
    text("Single click").color(Color::Muted).show(ui);
    choice(
        ui,
        "Single click action",
        &mut settings.single_click,
        &gestures::ClickAction::OPTIONS,
        field,
    );
    text("Double click").color(Color::Muted).show(ui);
    choice(
        ui,
        "Double click action",
        &mut settings.double_click,
        &gestures::ClickAction::OPTIONS,
        field,
    );
    if [settings.single_click, settings.double_click].contains(&gestures::ClickAction::SeekSides) {
        text("Sides seek by the arrow key interval. Center toggles playback.")
            .color(Color::Muted)
            .wrap(true)
            .show(ui);
    }
    text("Vertical scroll").color(Color::Muted).show(ui);
    choice(
        ui,
        "Vertical scroll",
        &mut settings.vertical_wheel,
        &gestures::WheelAction::OPTIONS,
        field,
    );
    text("Horizontal scroll").color(Color::Muted).show(ui);
    choice(
        ui,
        "Horizontal scroll",
        &mut settings.horizontal_wheel,
        &gestures::WheelAction::OPTIONS,
        field,
    );
    text("Hold video to fast forward")
        .color(Color::Muted)
        .show(ui);
    choice(
        ui,
        "Hold speed",
        &mut settings.hold_speed,
        &HOLD_SPEEDS,
        field,
    );
}

#[component]
fn playlist(ui: &mut Ui<'_>, settings: &mut Settings, field: f32) {
    checkbox("Resume recent files", &mut settings.resume).show(ui);
    checkbox("Restore local playlist", &mut settings.restore_playlist).show(ui);
    if settings.restore_playlist {
        text("Reopen paused on startup. Requires history and saves subtitle paths.")
            .color(Color::Muted)
            .wrap(true)
            .show(ui);
    }
    checkbox("Queue related episodes", &mut settings.auto_series).show(ui);
    checkbox(
        "Append files opened externally",
        &mut settings.append_external,
    )
    .show(ui);
    text("At end of file").color(Color::Muted).show(ui);
    choice(
        ui,
        "At end of file",
        &mut settings.after_file,
        &[
            (AfterFile::PlayNext, "Play next"),
            (AfterFile::PauseNext, "Open next paused"),
            (AfterFile::Stop, "Stop on current item"),
        ],
        field,
    );
    checkbox("Skip unreadable local files", &mut settings.skip_unreadable).show(ui);
}

#[component]
fn languages(ui: &mut Ui<'_>, settings: &mut Settings, field: f32) {
    text("Preferred audio language")
        .color(Color::Muted)
        .show(ui);
    choice(
        ui,
        "Audio language",
        &mut settings.languages.audio,
        Language::AUDIO_OPTIONS,
        field,
    );
    for (lane, label, value) in [
        (
            Lane::Primary,
            "Subtitle language",
            &mut settings.languages.subtitles,
        ),
        (
            Lane::Secondary,
            "Secondary subtitle language",
            &mut settings.languages.secondary,
        ),
    ] {
        column()
            .key(lane)
            .width(field)
            .gap(10.)
            .show(ui, |ui| subtitle_language(ui, label, value, lane, field));
    }
    checkbox(
        "Auto-select external subtitles",
        &mut settings.auto_subtitles,
    )
    .show(ui);
    checkbox("Auto-load local danmaku XML", &mut settings.auto_danmaku).show(ui);
    text("Language and auto-load choices apply to the next file.")
        .wrap(true)
        .font_size(12.)
        .color(Color::Muted)
        .show(ui);
}

#[component]
fn subtitles(ui: &mut Ui<'_>, settings: &mut Settings, field: f32) {
    checkbox("Reload edited subtitles", &mut settings.watch_subtitles).show(ui);
    tracks::style_controls(ui, &mut settings.caption_style, field, true);
}

#[component]
fn screenshots(
    ui: &mut Ui<'_>,
    settings: &mut Settings,
    field: f32,
    folder: Option<&std::path::Path>,
) -> Option<Action> {
    text("Screenshot format").weight(600).show(ui);
    choice(
        ui,
        "Screenshot format",
        &mut settings.screenshot_format,
        &capture::Format::OPTIONS,
        field,
    );
    text("Screenshot folder · keyboard shortcuts")
        .color(Color::Muted)
        .show(ui);
    text(folder.map_or_else(|| "Ask where to save".into(), |p| p.display().to_string()))
        .font_size(12.)
        .color(Color::Muted)
        .wrap(true)
        .show(ui);
    if button("Choose screenshot folder…")
        .width(field)
        .show(ui)
        .clicked()
    {
        return Some(Action::Choose(Picker::ScreenshotFolder));
    }
    if folder.is_some() && button("Ask every time").ghost().show(ui).clicked() {
        return Some(Action::ClearScreenshotFolder);
    }
    None
}

#[test]
fn preferences_survive_immediate_exit_and_keep_history_private() {
    let root = tempfile::tempdir().unwrap();
    let dirs = AppDirectories::isolated(root.path(), root.path());
    let open = || PlayerView::default().with_store(Preferences::new(&dirs));
    let mut view = open();
    view.apply(Action::ToggleHistory);
    for level in 1..=73 {
        view.apply(Action::Volume(level));
    }
    view.apply(Action::Mute);
    view.apply(Action::Speed(Speed::from_factor(1.37).unwrap()));
    view.apply(Action::Settings(Settings {
        caption_style: tracks::Style {
            scale: 125,
            lift: 10,
            ink: crate::subtitles::Ink::Mint,
            family: serde_json::from_str(r#""DejaVu Sans Mono""#).unwrap(),
            backdrop: crate::subtitles::Backdrop::Heavy,
            ..Default::default()
        }
        .into(),
        mix: crate::audio::Mix {
            channels: crate::audio::Channels::Right,
            balance: -25,
            replay: crate::audio::ReplayGain::Album,
            limiter: true,
        },
        equalizer: crate::audio::Equalizer {
            enabled: true,
            preamp: -3,
            bands: [2; 10],
        },
        languages: Languages {
            audio: Language::Japanese,
            subtitles: Some(Language::Simplified),
            secondary: Some(Language::English),
        },
        screenshot_format: capture::Format::Jpeg,
        single_click: gestures::ClickAction::Off,
        double_click: gestures::ClickAction::SeekSides,
        vertical_wheel: gestures::WheelAction::Zoom,
        horizontal_wheel: gestures::WheelAction::Off,
        seek_seconds: 10,
        hold_speed: Some(Speed::TRIPLE),
        on_open: sizing::OnOpen::Actual,
        sidebar_left: true,
        sidebar_width: 390,
        clock_mode: controls::ClockMode::Watch,
        auto_series: true,
        append_external: true,
        after_file: AfterFile::PauseNext,
        skip_unreadable: true,
        auto_hide_controls: false,
        network_previews: true,
        glass_controls: false,
        pause_on_open: true,
        pause_when_hidden: true,
        hardware_decode: false,
        keep_awake: KeepAwake::Video,
        auto_subtitles: false,
        auto_danmaku: true,
        danmaku_opacity: 62,
        watch_subtitles: true,
        resume: false,
        ..view.settings
    }));
    view.apply(Action::CaptionStyle(tracks::Styles {
        primary: view.settings.caption_style.primary,
        secondary: Some(tracks::Style {
            scale: 75,
            lift: 25,
            ink: crate::subtitles::Ink::Cyan,
            backdrop: crate::subtitles::Backdrop::Outline,
            bold: false,
            ..Default::default()
        }),
    }));
    let expected = view.settings;
    drop(view);
    let mut view = open();
    assert!(view.settings == expected);
    assert_eq!(view.danmaku.display.opacity, 62);
    assert!(!view.history.enabled());
    assert_eq!(view.settings.volume.gain(), 0.);
    view.apply(Action::Mute);
    assert_eq!(view.settings.volume.gain(), 0.73);
    view.apply(Action::Settings(Settings::default()));
    drop(view);
    let view = open();
    assert!(view.settings == Settings::default());
    assert!(!view.history.enabled());
}

#[test]
fn invalid_settings_do_not_create_unreachable_choices() {
    let root = tempfile::tempdir().unwrap();
    let store = Preferences::new(&AppDirectories::isolated(root.path(), root.path()));
    let settings = Settings {
        seek_seconds: 0,
        hold_speed: Some(Speed::HALF),
        danmaku_opacity: 255,
        sidebar_width: 1,
        caption_style: tracks::Style {
            scale: 0,
            lift: 256,
            ..Default::default()
        }
        .into(),
        ..Settings::default()
    };
    store.set(KEY, &settings).unwrap();
    assert!(Settings::load(&store) == Settings::default());
}

#[test]
fn old_language_settings_preserve_primary_and_leave_secondary_off() {
    let root = tempfile::tempdir().unwrap();
    let store = Preferences::new(&AppDirectories::isolated(root.path(), root.path()));
    let old = std::collections::BTreeMap::from([(
        "languages",
        std::collections::BTreeMap::from([("audio", "Japanese"), ("subtitles", "Simplified")]),
    )]);
    store.set(KEY, &old).unwrap();
    let mut settings = Settings::load(&store);
    assert_eq!(settings.languages.audio, Language::Japanese);
    assert_eq!(settings.languages.subtitles, Some(Language::Simplified));
    assert_eq!(settings.languages.secondary, None);
    settings.languages.subtitles = None;
    settings.languages.secondary = Some(Language::English);
    store.set(KEY, &settings).unwrap();
    assert!(Settings::load(&store) == settings);
}

#[test]
fn subtitle_preferences_have_independent_selectors() {
    struct Harness(Settings);
    impl TreeView for Harness {
        #[component]
        fn show(&mut self, ui: &mut Ui<'_>) {
            if let Some(Action::Settings(next)) =
                panel(ui, self.0, &sleep::Timer::default(), None, 300.)
            {
                self.0 = next;
            }
        }
    }
    let mut app = plico_tree::TreeTester::with_viewport(
        Harness(Settings::default()),
        plico_tree::Size::new(300., 520.),
    );
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        app.click("Sleep policy");
        app.click("Video only");
        assert_eq!(app.view().0.keep_awake, KeepAwake::Video);
    }
    assert!(!app.view().0.pause_on_open);
    app.click("Pause on open");
    assert!(app.view().0.pause_on_open);
    app.click("Volume limit");
    app.click("150%");
    assert_eq!(app.view().0.volume.limit(), 150);
    assert_eq!(app.view().0.volume.level(), 100);
    assert!(app.find("Double click action").is_none());
    app.click("Settings section");
    app.click("Mouse & trackpad");
    assert!(app.find("Pause on open").is_none());
    app.click("Double click action");
    app.click("Seek left / right");
    assert!(app.view().0.double_click == gestures::ClickAction::SeekSides);
    assert!(app.view().0.single_click == gestures::ClickAction::Toggle);
    app.click("Settings section");
    app.click("Window & video");
    app.click("Video window");
    app.click("Enter fullscreen");
    assert_eq!(app.view().0.on_open, sizing::OnOpen::Fullscreen);
    app.click("Settings section");
    app.click("Languages");
    let mut bottom = 0.;
    for (label, control) in [
        ("Preferred audio language", "Audio language"),
        ("Preferred subtitle language", "Subtitle language"),
        (
            "Preferred secondary language",
            "Secondary subtitle language",
        ),
    ] {
        let caption = app.text_bounds(label).unwrap();
        let bounds = app.find(control).unwrap().bounds;
        assert!(
            caption.y0 >= bottom && caption.y1 <= f64::from(bounds[1]),
            "{label}: {caption:?}, {bounds:?}"
        );
        bottom = f64::from(bounds[3]);
    }
    app.click("Secondary subtitle language");
    app.click("English");
    assert_eq!(app.view().0.languages.secondary, Some(Language::English));
    assert_eq!(app.view().0.languages.subtitles, Some(Language::Automatic));
    app.click("Subtitle language");
    app.click("Chinese");
    assert_eq!(app.view().0.languages.subtitles, Some(Language::Chinese));
    assert_eq!(app.view().0.languages.secondary, Some(Language::English));
}

#[test]
fn shared_subtitle_preferences_keep_their_original_shape() {
    let root = tempfile::tempdir().unwrap();
    let store = Preferences::new(&AppDirectories::isolated(root.path(), root.path()));
    let old = tracks::Style {
        scale: 150,
        lift: 25,
        ink: crate::subtitles::Ink::Mint,
        ..Default::default()
    };
    store
        .set(
            KEY,
            &std::collections::BTreeMap::from([("caption_style", old)]),
        )
        .unwrap();
    let styles = Settings::load(&store).caption_style;
    assert!(styles.primary == old);
    assert!(styles.secondary.is_none());
    assert!(styles.for_lane(Lane::Secondary) == tracks::Style { lift: 0, ..old });
}
