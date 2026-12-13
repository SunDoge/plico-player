use super::*;
use crate::subtitles::Family;

mod fonts;
use fonts::font_picker;

#[component]
pub(in crate::view) fn style_controls(
    ui: &mut Ui<'_>,
    styles: &mut Styles,
    field: f32,
    primary: bool,
) -> bool {
    let previous = *styles;
    let mut separate = styles.secondary.is_some();
    if primary || !separate {
        ui.keyed(Lane::Primary, |ui| {
            controls(ui, &mut styles.primary, field, Lane::Primary, primary)
        });
    }
    checkbox("Customize secondary subtitles", &mut separate).show(ui);
    if separate {
        let mut secondary = styles.for_lane(Lane::Secondary);
        ui.keyed(Lane::Secondary, |ui| {
            controls(ui, &mut secondary, field, Lane::Secondary, true)
        });
        styles.secondary = Some(secondary);
    } else {
        styles.secondary = None;
    }
    previous != *styles
}

#[component]
fn controls(ui: &mut Ui<'_>, style: &mut Style, field: f32, lane: Lane, position: bool) {
    let secondary = lane == Lane::Secondary;
    let label = |normal, other| if secondary { other } else { normal };
    choice(
        ui,
        label("Subtitle size", "Secondary subtitle size"),
        &mut style.scale,
        &SIZES,
        field,
    );
    if position {
        let offsets = [(0, "Top"), (10, "Lowered"), (25, "Upper third")];
        choice(
            ui,
            label("Subtitle position", "Secondary subtitle position"),
            &mut style.lift,
            if secondary { &offsets } else { &POSITIONS },
            field,
        );
    }
    text(label("Plain text subtitles", "Secondary plain text"))
        .weight(600)
        .show(ui);
    font_picker(
        ui,
        label("Subtitle font", "Secondary subtitle font"),
        &mut style.family,
        field,
    );
    checkbox(
        label("Bold subtitles", "Bold secondary subtitles"),
        &mut style.bold,
    )
    .show(ui);
    choice(
        ui,
        label("Subtitle color", "Secondary subtitle color"),
        &mut style.ink,
        &[
            (Ink::White, "White"),
            (Ink::Yellow, "Yellow"),
            (Ink::Cyan, "Cyan"),
            (Ink::Mint, "Mint"),
        ],
        field,
    );
    choice(
        ui,
        label("Subtitle background", "Secondary subtitle background"),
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
}

#[test]
fn secondary_customization_can_be_linked_again() {
    #[derive(Default)]
    struct Harness(Styles);
    impl TreeView for Harness {
        #[component]
        fn show(&mut self, ui: &mut Ui<'_>) {
            column().width(280.).gap(6.).show(ui, |ui| {
                if style_controls(ui, &mut self.0, 272., true) {
                    ui.request_rebuild();
                }
            });
        }
    }
    let mut app = plico_tree::TreeTester::with_viewport(
        Harness::default(),
        plico_tree::Size::new(300., 800.),
    );
    let mono: Family = serde_json::from_str(r#""DejaVu Sans Mono""#).unwrap();
    if mono.name().is_some() {
        app.advance(Duration::from_millis(100));
        app.click("Subtitle font");
        app.type_text("DejaVu Sans Mono");
        app.click("DejaVu Sans Mono");
        assert_eq!(app.view().0.primary.family.name(), mono.name());
        app.advance(Duration::from_millis(300));
        app.click("Subtitle font");
        app.type_text("NoFontWithThisName3495");
        assert!(app.has_text("No matching fonts"));
        app.click("Clear search");
        app.type_text("Default font");
        app.press_key("Enter");
        assert_eq!(app.view().0.primary.family.name(), None);
    }
    let toggle = "Customize secondary subtitles";
    app.click("Bold subtitles");
    assert!(!app.view().0.primary.bold);
    app.click("Subtitle color");
    app.click("Yellow");
    app.click(toggle);
    assert!(app.view().0.secondary.unwrap().ink == Ink::Yellow);
    app.click("Bold secondary subtitles");
    assert!(app.view().0.secondary.unwrap().bold);
    assert!(!app.view().0.primary.bold);
    app.click("Secondary subtitle color");
    app.click("Cyan");
    app.click("Secondary subtitle size");
    app.click("Size · 75%");
    app.click("Secondary subtitle position");
    app.click("Lowered");
    app.click("Secondary subtitle background");
    app.click("Thick outline");
    let secondary = app.view().0.secondary.unwrap();
    assert!(secondary.ink == Ink::Cyan && secondary.backdrop == Backdrop::Heavy);
    assert_eq!((secondary.scale, secondary.lift), (75, 10));
    let primary = app.view().0.primary;
    assert!(primary.ink == Ink::Yellow && primary.backdrop == Backdrop::Box);
    assert_eq!((primary.scale, primary.lift), (100, 0));
    app.click(toggle);
    assert!(app.view().0.secondary.is_none());
    assert!(app.view().0.for_lane(Lane::Secondary) == primary);
}
