use super::*;
use crate::language::{Language, Languages};
use crate::preferences::Writer;
use plico_platform::{
    app_dirs::{AppDirectories, AppDirectoryConfig},
    preferences::Preferences,
};

const KEY: &str = "playback-v1";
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
    pub caption_style: tracks::Style,
    pub seek_seconds: u8,
    pub clock_mode: controls::ClockMode,
    pub sidebar_left: bool,
    pub sidebar_width: u16,
    pub resume: bool,
    pub auto_series: bool,
    pub after_file: AfterFile,
    pub auto_hide_controls: bool,
    pub glass_controls: bool,
    pub pause_when_hidden: bool,
    pub hardware_decode: bool,
    pub auto_subtitles: bool,
    pub languages: Languages,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            mix: Default::default(),
            equalizer: Default::default(),
            volume: controls::Volume::default(),
            speed: Speed::NORMAL,
            caption_style: tracks::Style::default(),
            seek_seconds: 5,
            clock_mode: Default::default(),
            sidebar_left: false,
            sidebar_width: sidebar::DEFAULT_WIDTH,
            resume: true,
            auto_series: false,
            after_file: AfterFile::default(),
            auto_hide_controls: true,
            glass_controls: true,
            pause_when_hidden: false,
            hardware_decode: true,
            auto_subtitles: true,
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
        if !tracks::SIZES
            .iter()
            .any(|s| s.0 == settings.caption_style.scale)
        {
            settings.caption_style.scale = defaults.caption_style.scale;
        }
        if !tracks::POSITIONS
            .iter()
            .any(|s| s.0 == settings.caption_style.lift)
        {
            settings.caption_style.lift = defaults.caption_style.lift;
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

    fn with_store(mut self, store: Preferences) -> Self {
        self.settings = Settings::load(&store);
        self.keymap = shortcuts::Keymap::load(&store);
        self.key_store = Some(store.clone());
        self.bookmarks = bookmarks::Bookmarks::from_store(store.clone());
        self.history = crate::history::History::from_store(store.clone());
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

#[component]
pub(super) fn panel(
    ui: &mut Ui<'_>,
    mut settings: Settings,
    timer: &sleep::Timer,
    width: f32,
) -> Option<Action> {
    let before = settings;
    let mut help = false;
    let mut mode = timer.mode;
    let field = width - 16.;
    sidebar::scroller()
        .width(width)
        .height_full()
        .show(ui, |ui| {
            column().width(field).gap(10.).show(ui, |ui| {
                row().width_full().align(Align::Center).show(ui, |ui| {
                    text("Playback").weight(600).grow(1.).show(ui);
                    help = button("Shortcuts · F1")
                        .ghost()
                        .height(24.)
                        .padding_y(0.)
                        .show(ui)
                        .clicked();
                });
                text("Arrow key seek interval").color(Color::Muted).show(ui);
                choice(
                    ui,
                    "Seek interval",
                    &mut settings.seek_seconds,
                    &STEPS,
                    field,
                );
                checkbox("Auto-hide video controls", &mut settings.auto_hide_controls).show(ui);
                checkbox("Pause video when hidden", &mut settings.pause_when_hidden).show(ui);
                checkbox("Resume recent files", &mut settings.resume).show(ui);
                checkbox("Queue related episodes", &mut settings.auto_series).show(ui);
                checkbox("Sidebar on left", &mut settings.sidebar_left).show(ui);
                #[cfg(target_os = "linux")]
                checkbox("Hardware video decoding", &mut settings.hardware_decode).show(ui);
                checkbox("Glass controls", &mut settings.glass_controls).show(ui);
                if let Some(left) = timer.remaining() {
                    fmt!("Sleep timer · {} left", clock_text(left))
                        .color(Color::Muted)
                        .show(ui);
                    ui.request_rebuild_at(ui.now() + Duration::from_secs(1));
                } else {
                    text("Sleep timer").color(Color::Muted).show(ui);
                }
                choice(ui, "Sleep timer", &mut mode, sleep::OPTIONS, field);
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
                text("Playback clock").color(Color::Muted).show(ui);
                choice(
                    ui,
                    "Playback clock",
                    &mut settings.clock_mode,
                    &controls::ClockMode::OPTIONS,
                    field,
                );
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
                text("Language choices apply to the next file.")
                    .font_size(12.)
                    .color(Color::Muted)
                    .show(ui);
                text("Subtitles").weight(600).show(ui);
                tracks::style_controls(ui, &mut settings.caption_style, field, true);
                if button("Reset playback settings")
                    .ghost()
                    .disabled(settings == Settings::default())
                    .show(ui)
                    .clicked()
                {
                    settings = Settings::default();
                }
                text("Reset includes volume, mute, speed and EQ. History is unchanged.")
                    .font_size(12.)
                    .color(Color::Muted)
                    .show(ui);
            });
        });
    if mode != timer.mode {
        Some(Action::Sleep(mode))
    } else if help {
        Some(Action::Shortcuts)
    } else {
        (before != settings).then_some(Action::Settings(settings))
    }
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
            backdrop: crate::subtitles::Backdrop::Heavy,
        },
        mix: crate::audio::Mix {
            channels: crate::audio::Channels::Right,
            balance: -25,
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
        seek_seconds: 10,
        sidebar_left: true,
        sidebar_width: 390,
        clock_mode: controls::ClockMode::Watch,
        auto_series: true,
        after_file: AfterFile::PauseNext,
        auto_hide_controls: false,
        glass_controls: false,
        pause_when_hidden: true,
        hardware_decode: false,
        auto_subtitles: false,
        resume: false,
        ..view.settings
    }));
    let expected = view.settings;
    drop(view);
    let mut view = open();
    assert!(view.settings == expected);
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
        sidebar_width: 1,
        caption_style: tracks::Style {
            scale: 0,
            lift: 256,
            ..Default::default()
        },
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
            if let Some(Action::Settings(next)) = panel(ui, self.0, &sleep::Timer::default(), 300.)
            {
                self.0 = next;
            }
        }
    }
    let mut app = plico_tree::TreeTester::with_viewport(
        Harness(Settings::default()),
        plico_tree::Size::new(300., 1800.),
    );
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
