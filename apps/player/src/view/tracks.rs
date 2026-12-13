use super::*;
use crate::subtitles::{Backdrop, Ink};

pub(super) use crate::subtitles::Style;

pub(super) const SIZES: [(u16, &str); 5] = [
    (75, "Size · 75%"),
    (100, "Size · 100%"),
    (125, "Size · 125%"),
    (150, "Size · 150%"),
    (200, "Size · 200%"),
];
pub(super) const POSITIONS: [(u16, &str); 3] = [(0, "Bottom"), (10, "Raised"), (25, "Lower third")];

#[component]
pub(super) fn style_controls(
    ui: &mut Ui<'_>,
    style: &mut Style,
    field: f32,
    primary: bool,
) -> bool {
    let size = choice(ui, "Subtitle size", &mut style.scale, &SIZES, field);
    let position = primary && choice(ui, "Subtitle position", &mut style.lift, &POSITIONS, field);
    text("Plain text subtitles").weight(600).show(ui);
    let color = choice(
        ui,
        "Subtitle color",
        &mut style.ink,
        &[
            (Ink::White, "White"),
            (Ink::Yellow, "Yellow"),
            (Ink::Cyan, "Cyan"),
            (Ink::Mint, "Mint"),
        ],
        field,
    );
    let backdrop = choice(
        ui,
        "Subtitle background",
        &mut style.backdrop,
        &[
            (Backdrop::Box, "Black box"),
            (Backdrop::Dim, "Translucent box"),
            (Backdrop::Outline, "Outline"),
            (Backdrop::Heavy, "Thick outline"),
            (Backdrop::None, "No background"),
        ],
        field,
    );
    size || position || color || backdrop
}

#[component]
fn delay_controls(
    ui: &mut Ui<'_>,
    title: &'static str,
    ms: i32,
    step: i32,
    labels: [&'static str; 2],
    change: impl Fn(Option<i32>) -> Action,
) -> Option<Action> {
    let mut action = None;
    text(title).weight(600).show(ui);
    row()
        .width_full()
        .align(Align::Center)
        .gap(4.)
        .show(ui, |ui| {
            if button("−").tooltip(labels[0]).show(ui).clicked() {
                action = Some(change(Some(-step)));
            }
            fmt!("{ms:+} ms").grow(1.).show(ui);
            if button("+").tooltip(labels[1]).show(ui).clicked() {
                action = Some(change(Some(step)));
            }
            if button("Reset").disabled(ms == 0).ghost().show(ui).clicked() {
                action = Some(change(None));
            }
        });
    action
}

pub(super) fn audio_options(state: &Snapshot) -> impl Iterator<Item = (Option<i32>, &str)> {
    (!state.music()).then_some((None, "Off")).into_iter().chain(
        state
            .tracks
            .audio
            .iter()
            .map(|t| (Some(t.index), t.label.as_str())),
    )
}

pub(super) fn subtitle_options(
    state: &Snapshot,
    lane: Lane,
) -> impl Iterator<Item = (Option<usize>, &str)> {
    let other = match lane {
        Lane::Primary => state.secondary.track,
        Lane::Secondary => state.primary.track,
    };
    std::iter::once((None, "Off")).chain(
        state
            .tracks
            .subtitles
            .iter()
            .enumerate()
            .filter(move |(i, _)| Some(*i) != other)
            .map(|(i, t)| (Some(i), t.label.as_str())),
    )
}

#[component]
pub(super) fn panel(
    ui: &mut Ui<'_>,
    state: &Snapshot,
    width: f32,
    mut style: Style,
    outputs: &outputs::Outputs,
) -> Option<Action> {
    let mut action = None;
    let tracks = &state.tracks;
    let mut audio = state.audio;

    let field = width - 16.;
    sidebar::scroller()
        .width(width)
        .height_full()
        .show(ui, |ui| {
            column().width(field).gap(8.).show(ui, |ui| {
                if state.seekable
                    && tracks.videos.len() > 1
                    && let Some(mut video) = tracks.video_index
                {
                    text("Video").weight(600).show(ui);
                    let options = tracks
                        .videos
                        .iter()
                        .map(|v| (v.index, v.label.as_str()))
                        .collect::<Vec<_>>();
                    if choice(ui, "Video track", &mut video, &options, field) {
                        action = Some(Action::VideoTrack(video));
                    }
                }
                text("Audio").weight(600).show(ui);
                let options = audio_options(state).collect::<Vec<_>>();
                if choice(ui, "Audio track", &mut audio, &options, field) {
                    action = Some(Action::Audio(audio));
                }
                row().gap(4.).show(ui, |ui| {
                    if state.seekable
                        && tracks.has_video
                        && button("Load audio…")
                            .tooltip("Load external audio")
                            .ghost()
                            .show(ui)
                            .clicked()
                    {
                        action = Some(Action::Choose(Picker::Audio));
                    }
                    if !tracks.audio.is_empty()
                        && button("Audio effects…")
                            .tooltip("Audio effects")
                            .ghost()
                            .show(ui)
                            .clicked()
                    {
                        action = Some(Action::Panel(Panel::Equalizer));
                    }
                });
                if state.can_sync_audio()
                    && let Some(change) = delay_controls(
                        ui,
                        "Audio delay",
                        state.audio_delay_ms,
                        50,
                        ["Earlier", "Later"],
                        Action::AudioDelay,
                    )
                {
                    action = Some(change);
                }
                if !tracks.audio.is_empty()
                    && let Some(change) = outputs.show(ui, state, field)
                {
                    action = Some(change);
                }
                for lane in [Lane::Primary, Lane::Secondary] {
                    if lane == Lane::Secondary && !tracks.has_video {
                        continue;
                    }
                    column()
                        .key(("subtitles", lane as usize))
                        .width(field)
                        .gap(8.)
                        .show(ui, |ui| {
                            if let Some(change) = subtitle_controls(ui, state, lane, field) {
                                action = Some(change);
                            }
                        });
                }
                if state.has_subtitles()
                    && style_controls(ui, &mut style, field, state.primary.track.is_some())
                {
                    action = Some(Action::CaptionStyle(style));
                }
                if !tracks.chapters.is_empty()
                    && let Some(change) = chapters(ui, state, field)
                {
                    action = Some(change);
                }
            });
        });
    action
}

#[component]
fn subtitle_controls(ui: &mut Ui<'_>, state: &Snapshot, lane: Lane, field: f32) -> Option<Action> {
    let (selected, title, load, delay, labels) = match lane {
        Lane::Primary => (
            &state.primary,
            "Subtitles",
            "Load subtitles…",
            "Subtitle delay",
            ["Earlier", "Later"],
        ),
        Lane::Secondary => (
            &state.secondary,
            "Secondary subtitles",
            "Load secondary subtitles…",
            "Secondary delay",
            ["Earlier", "Later"],
        ),
    };
    text(title).weight(600).show(ui);
    let options = subtitle_options(state, lane).collect::<Vec<_>>();
    let mut track = selected.track;
    let mut action = choice(
        ui,
        if lane == Lane::Primary {
            "Subtitle track"
        } else {
            "Secondary subtitle track"
        },
        &mut track,
        &options,
        field,
    )
    .then_some(Action::Subtitle(lane, track));
    if button(load).ghost().show(ui).clicked() {
        action = Some(Action::Choose(Picker::Subtitle(lane)));
    }
    if let Some(index) = selected.track {
        if let Some(track) = state.tracks.subtitles.get(index)
            && let Some(path) = &track.external
            && !path
                .to_bytes()
                .last_chunk::<4>()
                .is_some_and(|ext| ext.eq_ignore_ascii_case(b".sup"))
        {
            use encoding_rs::*;
            let options = [
                (None, "Encoding · Auto"),
                (Some(GB18030), "Chinese · GB18030 / GBK"),
                (Some(BIG5), "Chinese · Big5"),
                (Some(SHIFT_JIS), "Japanese · Shift JIS"),
                (Some(EUC_JP), "Japanese · EUC-JP"),
                (Some(EUC_KR), "Korean · EUC-KR"),
                (Some(WINDOWS_1252), "Western · Windows-1252"),
                (Some(WINDOWS_1251), "Cyrillic · Windows-1251"),
                (Some(WINDOWS_1256), "Arabic · Windows-1256"),
                (Some(UTF_16LE), "UTF-16 LE"),
                (Some(UTF_16BE), "UTF-16 BE"),
            ];
            let mut charset = track.charset;
            if choice(ui, "Subtitle encoding", &mut charset, &options, field) {
                action = Some(Action::Charset(lane, index, charset));
            }
        }
        let browse = match lane {
            Lane::Primary => "Browse subtitles…",
            Lane::Secondary => "Browse secondary subtitles…",
        };
        if state.seekable
            && button(browse)
                .tooltip("Search this subtitle track")
                .ghost()
                .show(ui)
                .clicked()
        {
            action = Some(Action::Browse(lane));
        }
        if let Some(change) = delay_controls(ui, delay, selected.delay_ms, 100, labels, |delta| {
            Action::Delay(lane, delta)
        }) {
            action = Some(change);
        }
    }
    action
}

pub(super) fn caption_metrics(ui: &Ui<'_>, style: Style, floating: bool) -> (f32, f32) {
    let size = (ui.viewport_width() * 0.026).clamp(16., 44.) * f32::from(style.scale) / 100.;
    let height = (ui.viewport_size()[1] - if floating { 0. } else { 172. }).max(0.);
    (size, height * f32::from(style.lift) / 100.)
}

#[component]
pub(super) fn caption(ui: &mut Ui<'_>, caption: &str, floating: bool, style: Style, lane: Lane) {
    let (size, lift) = caption_metrics(ui, style, floating);
    let offset = (if floating { 108. } else { 12. }) + lift;
    let layer = column().key(("text", lane as usize)).width_full();
    match lane {
        Lane::Primary => layer.absolute_bottom_right(0., offset),
        Lane::Secondary => layer.absolute(0., if floating { 68. } else { 12. }),
    }
    .align(Align::Center)
    .padding_x(12.)
    .show(ui, |ui| {
        column()
            .background(Color::Literal(0x101010))
            .radius(5.)
            .padding_x(10.)
            .padding_y(4.)
            .show(ui, |ui| {
                text(caption)
                    .font_size(size)
                    .weight(600)
                    .color(Color::Literal(style.ink.rgb()))
                    .wrap(true)
                    .text_align(Align::Center)
                    .show(ui);
            });
    });
}

#[component]
fn chapters(ui: &mut Ui<'_>, state: &Snapshot, width: f32) -> Option<Action> {
    text("Chapters").weight(600).show(ui);
    let tracks = &state.tracks;
    let mut selected = tracks.chapter_at(state.position);
    let labels: Vec<_> = tracks
        .chapters
        .iter()
        .map(|c| format!("{}   {}", clock_text(c.start), c.title))
        .collect();
    let options: Vec<_> = labels
        .iter()
        .enumerate()
        .map(|(i, label)| SelectOption::new(i, Some(i), label))
        .collect();
    let mut target = None;
    if select("Chapter", &mut selected, &options)
        .placeholder("Choose chapter")
        .disabled(!state.seekable)
        .width(width)
        .show(ui)
    {
        target = selected;
    }
    row().width(width).gap(6.).show(ui, |ui| {
        for (forward, title) in [(false, "Previous"), (true, "Next")] {
            let index = tracks.chapter_target(state.position, forward);
            if button(title)
                .key(forward)
                .grow(1.)
                .disabled(!state.seekable || index.is_none())
                .show(ui)
                .clicked()
            {
                target = index;
            }
        }
    });
    target.map(|i| Action::Seek {
        position: tracks.chapters[i].start,
        now: ui.now(),
    })
}

#[test]
fn dual_tracks_have_separate_rows_and_file_pickers() {
    struct Harness(Snapshot, Option<Action>);
    impl TreeView for Harness {
        #[component]
        fn show(&mut self, ui: &mut Ui<'_>) {
            if let Some(action) = panel(
                ui,
                &self.0,
                272.,
                Style::default(),
                &outputs::Outputs::default(),
            ) {
                self.1 = Some(action);
            }
        }
    }
    let mut state = Snapshot::default();
    let tracks = std::sync::Arc::make_mut(&mut state.tracks);
    tracks.has_video = true;
    state.primary.track = Some(tracks.attach(std::path::Path::new("primary.srt")).unwrap());
    state.secondary.track = Some(
        tracks
            .attach(std::path::Path::new("secondary.srt"))
            .unwrap(),
    );
    let mut app = plico_tree::TreeTester::with_viewport(
        Harness(state, None),
        plico_tree::Size::new(272., 960.),
    );
    let mut bottom = 0.;
    for label in [
        "Subtitles",
        "Load subtitles…",
        "Subtitle delay",
        "Secondary subtitles",
        "Load secondary subtitles…",
        "Secondary delay",
    ] {
        let (top, end) = if label.starts_with("Load") {
            let bounds = app.find(label).unwrap().bounds;
            (f64::from(bounds[1]), f64::from(bounds[3]))
        } else {
            let rect = app.text_bounds(label).unwrap();
            (rect.y0, rect.y1)
        };
        assert!(top >= bottom, "overlap at {label}");
        bottom = end;
    }
    app.click("Load secondary subtitles…");
    assert!(matches!(
        app.view().1,
        Some(Action::Choose(Picker::Subtitle(Lane::Secondary)))
    ));
}
