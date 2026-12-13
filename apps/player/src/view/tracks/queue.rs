use super::*;
use crate::language::{Language, Languages};

// An absent override inherits Settings, even if Settings changes later.
// A subtitle lane explicitly switched off is different from an untagged track.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum Caption {
    #[default]
    Inherit,
    Off,
    Prefer(Language),
}

impl Caption {
    fn from_lane(state: &Snapshot, lane: Lane) -> Self {
        if state.tracks.subtitles.is_empty() || (lane == Lane::Secondary && !state.tracks.has_video)
        {
            return Self::Inherit;
        }
        let Some(i) = state.subtitle(lane).track else {
            return Self::Off;
        };
        state
            .tracks
            .subtitles
            .get(i)
            .and_then(|t| t.language)
            .map_or(Self::Inherit, Self::Prefer)
    }

    fn apply(self, default: Option<Language>) -> Option<Language> {
        match self {
            Self::Inherit => default,
            Self::Off => None,
            Self::Prefer(language) => Some(language),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Inherit => "Settings",
            Self::Off => "Off",
            Self::Prefer(language) => name(language),
        }
    }
}

fn name(language: Language) -> &'static str {
    Language::OPTIONS
        .iter()
        .find(|(value, _)| *value == language)
        .unwrap()
        .1
}

#[derive(Debug, Default, Clone, Copy, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub(in crate::view) struct QueueLanguages {
    audio: Option<Language>,
    primary: Caption,
    secondary: Caption,
}

impl QueueLanguages {
    pub(in crate::view) fn valid(self) -> bool {
        // Unknown serialized language names deserialize to Automatic. A queue
        // can only prefer a concrete tag, inherit Settings or disable a lane.
        self.audio != Some(Language::Automatic)
            && ![self.primary, self.secondary].contains(&Caption::Prefer(Language::Automatic))
    }

    pub(in crate::view) fn selected(state: &Snapshot) -> Self {
        let audio = state
            .tracks
            .audio
            .iter()
            .find(|t| Some(t.index) == state.audio)
            .and_then(|t| t.language);
        Self {
            audio,
            primary: Caption::from_lane(state, Lane::Primary),
            secondary: Caption::from_lane(state, Lane::Secondary),
        }
    }

    pub(in crate::view) fn apply(self, defaults: Languages) -> Languages {
        Languages {
            audio: self.audio.unwrap_or(defaults.audio),
            subtitles: self.primary.apply(defaults.subtitles),
            secondary: self.secondary.apply(defaults.secondary),
        }
    }
}

#[component]
pub(super) fn controls(
    ui: &mut Ui<'_>,
    state: &Snapshot,
    queue: &playlist::Playlist,
) -> Option<Action> {
    let saved = queue.languages;
    let active = saved != QueueLanguages::default();
    if queue.files.len() < 2 && !active {
        return None;
    }
    let selected = QueueLanguages::selected(state);
    if !active && selected == QueueLanguages::default() {
        return None;
    }
    text("Playlist languages").weight(600).show(ui);
    if active {
        text(format!(
            "Audio · {}\nSubtitles · {}\nSecondary · {}",
            saved.audio.map_or("Settings", name),
            saved.primary.label(),
            saved.secondary.label()
        ))
        .wrap(true)
        .color(Color::Muted)
        .show(ui);
    }
    if button(if active {
        "Update from current tracks"
    } else {
        "Use current languages"
    })
    .tooltip("Match audio and subtitle languages on later opens in this playlist")
    .disabled(selected == saved || selected == QueueLanguages::default())
    .width_full()
    .show(ui)
    .clicked()
    {
        return Some(Action::QueueLanguages(selected));
    }
    if active
        && button("Use settings again")
            .ghost()
            .width_full()
            .show(ui)
            .clicked()
    {
        return Some(Action::QueueLanguages(QueueLanguages::default()));
    }
    None
}

#[test]
fn playlist_controls_capture_and_clear_only_tagged_choices() {
    struct Panel(playlist::Playlist, Snapshot);
    impl TreeView for Panel {
        #[component]
        fn show(&mut self, ui: &mut Ui<'_>) {
            column().width_full().show(ui, |ui| {
                if let Some(Action::QueueLanguages(choice)) = controls(ui, &self.1, &self.0) {
                    self.0.languages = choice;
                    ui.request_rebuild();
                }
            });
        }
    }
    let mut state = Snapshot::default();
    let tracks = std::sync::Arc::make_mut(&mut state.tracks);
    tracks.has_video = true;
    let i = tracks.attach(std::path::Path::new("show.srt")).unwrap();
    tracks.subtitles[i].language = Some(Language::Traditional);
    state.primary.track = Some(i);
    let mut list = playlist::Playlist::default();
    list.replace(vec!["one.mkv".into(), "two.mkv".into()]);
    let mut app = plico_tree::TreeTester::with_viewport(
        Panel(list, state),
        plico_tree::Size::new(272., 480.),
    );
    app.click("Use current languages");
    let settings = Languages {
        audio: Language::Japanese,
        subtitles: None,
        secondary: Some(Language::English),
    };
    let saved = app.view().0.languages.apply(settings);
    assert_eq!(saved.audio, Language::Japanese);
    assert_eq!(saved.subtitles, Some(Language::Traditional));
    assert_eq!(saved.secondary, None);
    app.click("Use settings again");
    assert!(app.view().0.languages.apply(settings) == settings);
    let state = &mut app.view_mut().1;
    std::sync::Arc::make_mut(&mut state.tracks).subtitles[i].language = None;
    assert_eq!(
        QueueLanguages::selected(state).apply(settings).subtitles,
        None
    );
}
