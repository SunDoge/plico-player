use super::*;
use crate::audio::{Channels, Equalizer, FREQUENCIES, Mix, ReplayGain};

mod presets;
pub(super) use presets::Presets;

const PRESETS: [(&str, i8, [i8; 10]); 5] = [
    ("Flat", 0, [0; 10]),
    ("Voice", -5, [-6, -5, -4, -2, 0, 2, 3, 2, 0, -2]),
    ("Bass boost", -7, [5, 5, 3, 1, 0, 0, 0, 0, 0, 0]),
    ("Treble boost", -6, [0, 0, 0, 0, 0, 0, 1, 3, 4, 4]),
    ("Night", -2, [-8, -6, -4, -2, 0, 1, 1, 0, -2, -4]),
];

#[component]
pub(super) fn panel(
    ui: &mut Ui<'_>,
    presets: &mut Presets,
    mut settings: settings::Settings,
    levels: crate::ffmpeg::ReplayLevels,
    width: f32,
) -> Option<Action> {
    let eq = &mut settings.equalizer;
    let before = (*eq, settings.mix);
    let field = width - 16.;
    let mut back = false;
    sidebar::scroller()
        .width(width)
        .height_full()
        .show(ui, |ui| {
            column().width(field).gap(3.).show(ui, |ui| {
                row().width_full().align(Align::Center).show(ui, |ui| {
                    text("Audio").weight(600).grow(1.).show(ui);
                    back = button("Tracks").ghost().show(ui).clicked();
                });
                routing(ui, &mut settings.mix, field);
                checkbox("Peak limiter", &mut settings.mix.limiter).show(ui);
                text("ReplayGain").color(Color::Muted).show(ui);
                choice(
                    ui,
                    "ReplayGain mode",
                    &mut settings.mix.replay,
                    &[
                        (ReplayGain::Off, "Off"),
                        (ReplayGain::Track, "Track"),
                        (ReplayGain::Album, "Album"),
                    ],
                    field,
                );
                if settings.mix.replay != ReplayGain::Off {
                    let message = match settings.mix.replay.adjustment(levels) {
                        Some((mode, gain)) => {
                            let source = if mode == ReplayGain::Album {
                                "Album"
                            } else {
                                "Track"
                            };
                            format!("{source} gain · {:+.1} dB", 20. * gain.log10())
                        }
                        None => "No matching gain tag".into(),
                    };
                    text(message).color(Color::Muted).font_size(12.).show(ui);
                }
                divider().show(ui);
                row().width_full().align(Align::Center).show(ui, |ui| {
                    checkbox("Equalizer", &mut eq.enabled).show(ui);
                    column().grow(1.).show(ui, |_| {});
                    if button("Reset")
                        .ghost()
                        .disabled(*eq == Equalizer::default())
                        .show(ui)
                        .clicked()
                    {
                        *eq = Equalizer::default();
                    }
                });
                presets.show(ui, eq, field);
                if gain(ui, "Preamp", &mut eq.preamp, field) {
                    eq.enabled = true;
                }
                divider().show(ui);
                for (hz, db) in FREQUENCIES.into_iter().zip(&mut eq.bands) {
                    ui.keyed(hz, |ui| {
                        let label = if hz >= 1000 {
                            format!("{} kHz", hz / 1000)
                        } else {
                            format!("{hz} Hz")
                        };
                        if gain(ui, &label, db, field) {
                            eq.enabled = true;
                        }
                    });
                }
                if eq.enabled && eq.preamp + eq.bands.iter().copied().max().unwrap_or(0) > 0 {
                    text("Lower preamp if loud passages distort.")
                        .font_size(12.)
                        .color(Color::Muted)
                        .show(ui);
                }
            });
        });
    if back {
        Some(Action::Panel(Panel::Tracks))
    } else {
        ((*eq, settings.mix) != before).then_some(Action::Settings(settings))
    }
}

#[component]
fn gain(ui: &mut Ui<'_>, label: &str, db: &mut i8, width: f32) -> bool {
    let mut value = f64::from(*db);
    row()
        .width_full()
        .align(Align::Center)
        .gap(6.)
        .show(ui, |ui| {
            row().width(56.).show(ui, |ui| {
                text(label).font_size(12.).show(ui);
            });
            let changed = slider(label, &mut value, -12.0..=12.)
                .width(width - 112.)
                .height(24.)
                .step(1.)
                .retain_value_while_pressed()
                .show(ui)
                .changed();
            if changed {
                *db = value.round() as i8;
            }
            fmt!("{db:+} dB")
                .font_size(12.)
                .color(Color::Muted)
                .show(ui);
            changed
        })
        .inner
}

#[component]
fn routing(ui: &mut Ui<'_>, mix: &mut Mix, width: f32) {
    choice(
        ui,
        "Channels",
        &mut mix.channels,
        &[
            (Channels::Stereo, "Stereo"),
            (Channels::Mono, "Mono"),
            (Channels::Left, "Left channel only"),
            (Channels::Right, "Right channel only"),
            (Channels::Swap, "Swap left and right"),
        ],
        width,
    );
    row().width_full().align(Align::Center).show(ui, |ui| {
        let label = match mix.balance {
            0 => "Balance · Center".to_owned(),
            v => format!("Balance · {} {}%", if v < 0 { "L" } else { "R" }, v.abs()),
        };
        text(label).font_size(12.).grow(1.).show(ui);
        if button("Center")
            .ghost()
            .disabled(mix.balance == 0)
            .show(ui)
            .clicked()
        {
            mix.balance = 0;
        }
    });
    let mut value = f64::from(mix.balance);
    if slider("Balance", &mut value, -100.0..=100.)
        .width(width)
        .height(24.)
        .step(1.)
        .retain_value_while_pressed()
        .show(ui)
        .changed()
    {
        mix.balance = value.round() as i8;
    }
}

#[test]
fn replaygain_can_change_without_enabling_eq() {
    #[derive(Default)]
    struct Harness(settings::Settings, Presets);
    impl TreeView for Harness {
        #[component]
        fn show(&mut self, ui: &mut Ui<'_>) {
            if let Some(Action::Settings(settings)) = panel(
                ui,
                &mut self.1,
                self.0,
                crate::ffmpeg::ReplayLevels {
                    track: Some(0.5),
                    album: None,
                },
                272.,
            ) {
                self.0 = settings;
                ui.request_rebuild();
            }
        }
    }
    let mut app = plico_tree::TreeTester::with_viewport(
        Harness::default(),
        plico_tree::Size::new(272., 560.),
    );
    app.click("Peak limiter");
    assert!(app.view().0.mix.limiter);
    for (name, mode) in [
        ("Album", ReplayGain::Album),
        ("Track", ReplayGain::Track),
        ("Off", ReplayGain::Off),
    ] {
        app.click("ReplayGain mode");
        app.click(name);
        assert_eq!(app.view().0.mix.replay, mode);
        assert!(app.view().0.mix.limiter);
        assert!(!app.view().0.equalizer.enabled);
        assert_eq!(
            app.has_text("Track gain · -6.0 dB"),
            mode != ReplayGain::Off
        );
    }
}
