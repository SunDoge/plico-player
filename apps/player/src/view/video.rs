use super::*;
use crate::playback::{Aspect, Loop, VideoTool};

#[component]
pub(super) fn panel(ui: &mut Ui<'_>, state: &Snapshot, width: f32) -> Option<Action> {
    let mut action = None;
    let mut geometry = state.geometry;
    let field = width - 16.;
    sidebar::scroller()
        .width(width)
        .height_full()
        .show(ui, |ui| {
            column().width(field).gap(8.).show(ui, |ui| {
                if !state.music() {
                    row().width(field).align(Align::Center).show(ui, |ui| {
                        text("Video").weight(600).grow(1.).show(ui);
                        if button("Reset video")
                            .ghost()
                            .disabled(geometry == Default::default())
                            .show(ui)
                            .clicked()
                        {
                            geometry = Default::default();
                        }
                    });
                    if let Some(transfer) = state.tracks.video().and_then(|v| v.hdr) {
                        use crate::playback::ToneMap;
                        fmt!("HDR ({transfer}) → SDR").weight(600).show(ui);
                        choice(
                            ui,
                            "Tone mapping",
                            &mut geometry.tone_map,
                            &[
                                (ToneMap::Auto, "Auto · libplacebo"),
                                (ToneMap::Bt2390, "BT.2390"),
                                (ToneMap::Reinhard, "Reinhard"),
                                (ToneMap::Hable, "Hable"),
                            ],
                            field,
                        );
                    }
                    use crate::playback::Anime4k;
                    choice(
                        ui,
                        "Anime4K upscaling",
                        &mut geometry.anime4k,
                        &[
                            (Anime4k::Off, "Off"),
                            (Anime4k::Light, "Light · CNN S"),
                            (Anime4k::Balanced, "Balanced · CNN M"),
                            (Anime4k::Quality, "Quality · CNN L"),
                        ],
                        field,
                    );
                    if geometry.anime4k != Anime4k::Off {
                        text("Up to 2× · 4096 px long edge. Skips scales of 1.2× or less.")
                            .color(Color::Muted)
                            .wrap(true)
                            .show(ui);
                    }
                    use crate::playback::Deinterlace;
                    text("Deinterlace").weight(600).show(ui);
                    choice(
                        ui,
                        "Deinterlace mode",
                        &mut geometry.deinterlace,
                        &[
                            (Deinterlace::Auto, "Auto · follow source"),
                            (Deinterlace::Off, "Off · weave"),
                            (Deinterlace::Top, "Top field first"),
                            (Deinterlace::Bottom, "Bottom field first"),
                        ],
                        field,
                    );
                    checkbox("Motion adaptive · BWDIF", &mut geometry.adaptive_fields)
                        .disabled(geometry.deinterlace == Deinterlace::Off)
                        .show(ui);
                    text("Aspect ratio").weight(600).show(ui);
                    let aspects = [
                        (Aspect::Original, "Original"),
                        (Aspect::Wide, "16:9"),
                        (Aspect::Classic, "4:3"),
                        (Aspect::Cinema, "2.35:1"),
                        (Aspect::Square, "1:1"),
                        (Aspect::Portrait, "9:16"),
                    ];
                    choice(ui, "Aspect ratio", &mut geometry.aspect, &aspects, field);
                    text("Center crop").weight(600).show(ui);
                    if choice(ui, "Center crop", &mut geometry.crop, &aspects, field) {
                        geometry.selection = Default::default();
                    }
                    if geometry.selection != Default::default() {
                        if button("Clear custom crop").width_full().show(ui).clicked() {
                            geometry.selection = Default::default();
                        }
                    } else {
                        text("Shift-drag on the video to crop.")
                            .color(Color::Muted)
                            .wrap(true)
                            .show(ui);
                    }
                    let mut percent = f64::from(geometry.zoom.percent());
                    row().width_full().align(Align::Center).show(ui, |ui| {
                        fmt!("Zoom {}%", geometry.zoom.percent())
                            .weight(600)
                            .grow(1.)
                            .show(ui);
                        if button("Fit")
                            .tooltip("Reset zoom and pan")
                            .ghost()
                            .disabled(geometry.zoom.percent() == 100)
                            .show(ui)
                            .clicked()
                        {
                            geometry.zoom = Default::default();
                        }
                    });
                    if slider(
                        "Zoom",
                        &mut percent,
                        100.0..=f64::from(crate::playback::Zoom::MAX),
                    )
                    .step(1.)
                    .width(field)
                    .height(24.)
                    .retain_value_while_pressed()
                    .show(ui)
                    .changed()
                    {
                        geometry.zoom = geometry.zoom.resized(percent.round() as u16, [0.; 2]);
                    }
                    text("Rotation").weight(600).show(ui);
                    let turns = [
                        (0, "0°"),
                        (1, "90° clockwise"),
                        (2, "180°"),
                        (3, "90° counterclockwise"),
                    ];
                    choice(ui, "Rotation", &mut geometry.turns, &turns, field);
                    row().width_full().gap(16.).show(ui, |ui| {
                        checkbox("Mirror", &mut geometry.mirror).show(ui);
                        checkbox("Flip", &mut geometry.flip).show(ui);
                    });
                    text("Frame").weight(600).show(ui);
                    row().width_full().gap(6.).show(ui, |ui| {
                        for (forward, label) in [(false, "Previous"), (true, "Next")] {
                            if button(label)
                                .key(forward)
                                .grow(1.)
                                .disabled(!state.seekable)
                                .show(ui)
                                .clicked()
                            {
                                action = Some(Action::Tool(VideoTool::Frame(forward)));
                            }
                        }
                    });
                    for (label, command, captions) in [
                        ("Save frame…", Action::Capture, false),
                        ("Save with subtitles…", Action::CaptureSubtitles, true),
                        ("Copy frame", Action::CopyFrame(false), false),
                        ("Copy with subtitles", Action::CopyFrame(true), true),
                    ] {
                        if (!captions || state.has_subtitles())
                            && button(label)
                                .key(label)
                                .width(field)
                                .disabled(state.frame.is_none())
                                .show(ui)
                                .clicked()
                        {
                            action = Some(command);
                        }
                    }
                    color_controls(ui, &mut geometry.color, field);
                    if geometry != state.geometry {
                        action = Some(Action::Tool(VideoTool::VideoSettings(geometry)));
                    }
                }
                row().width_full().align(Align::Center).show(ui, |ui| {
                    text("A–B loop").weight(600).grow(1.).show(ui);
                    if button("Edit…")
                        .ghost()
                        .disabled(!jump::available(state))
                        .show(ui)
                        .clicked()
                    {
                        action = Some(Action::EditLoop);
                    }
                });
                let label = match state.region {
                    Loop::Off => "Set start",
                    Loop::Start(_) => "Set end",
                    Loop::Range(..) => "Clear loop",
                };
                if let Loop::Start(a) | Loop::Range(a, _) = state.region {
                    let end = match state.region {
                        Loop::Range(_, b) => jump::timestamp(b),
                        _ => "…".to_string(),
                    };
                    fmt!("{} – {}", jump::timestamp(a), end)
                        .color(Color::Muted)
                        .show(ui);
                }
                row().gap(8.).show(ui, |ui| {
                    if button(label).disabled(!state.seekable).show(ui).clicked() {
                        action = Some(Action::Tool(VideoTool::Mark));
                    }
                    if matches!(state.region, Loop::Start(_))
                        && button("Cancel").ghost().show(ui).clicked()
                    {
                        action = Some(Action::Tool(VideoTool::ClearLoop));
                    }
                });
            });
        });
    action
}

#[component]
fn color_controls(ui: &mut Ui<'_>, color: &mut crate::playback::ColorControls, width: f32) {
    row().width(width).align(Align::Center).show(ui, |ui| {
        text("Picture").weight(600).grow(1.).show(ui);
        if button("Reset")
            .ghost()
            .disabled(*color == Default::default())
            .show(ui)
            .clicked()
        {
            *color = Default::default();
        }
    });
    for (name, offset, limit) in [
        ("Brightness", &mut color.brightness, 100.),
        ("Contrast", &mut color.contrast, 100.),
        ("Saturation", &mut color.saturation, 100.),
        ("Hue", &mut color.hue, 180.),
        ("Gamma", &mut color.gamma, 100.),
        ("Temperature", &mut color.temperature, 100.),
    ] {
        ui.keyed(name, |ui| {
            let mut value = f64::from(*offset);
            row().width(width).align(Align::Center).show(ui, |ui| {
                row().width(92.).show(ui, |ui| {
                    text(name).font_size(13.).show(ui);
                });
                if slider(name, &mut value, -limit..=limit)
                    .step(1.)
                    .width(width - 134.)
                    .height(26.)
                    .retain_value_while_pressed()
                    .show(ui)
                    .changed()
                {
                    *offset = value.round() as i16;
                }
                let unit = if name == "Hue" { "°" } else { "" };
                fmt!("{offset}{unit}").font_size(12.).show(ui);
            });
        });
    }
}

#[test]
fn upscaler_and_deinterlace_preserve_other_picture_settings() {
    use crate::playback::Anime4k;
    struct Harness(Snapshot);
    impl TreeView for Harness {
        #[component]
        fn show(&mut self, ui: &mut Ui<'_>) {
            if let Some(Action::Tool(VideoTool::VideoSettings(settings))) = panel(ui, &self.0, 272.)
            {
                self.0.geometry = settings;
                ui.request_rebuild();
            }
        }
    }
    let mut state = Snapshot::default();
    state.geometry.mirror = true;
    let original = state.geometry;
    let mut app =
        plico_tree::TreeTester::with_viewport(Harness(state), plico_tree::Size::new(272., 600.));
    app.click("Anime4K upscaling");
    app.click("Balanced · CNN M");
    let mut expected = original;
    expected.anime4k = Anime4k::Balanced;
    assert!(app.view().0.geometry == expected);
    app.click("Anime4K upscaling");
    app.click("Off");
    assert!(app.view().0.geometry == original);
    app.click("Deinterlace mode");
    app.click("Bottom field first");
    let mut expected = original;
    expected.deinterlace = crate::playback::Deinterlace::Bottom;
    assert!(app.view().0.geometry == expected);
    app.click("Motion adaptive · BWDIF");
    expected.adaptive_fields = true;
    assert!(app.view().0.geometry == expected);
    app.click("Reset video");
    assert!(app.view().0.geometry == Default::default());
}
