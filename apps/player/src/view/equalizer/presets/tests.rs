use super::*;
use plico_platform::app_dirs::AppDirectories;
use plico_tree::{Size, TreeTester};

struct Harness {
    presets: Presets,
    eq: Equalizer,
}

impl TreeView for Harness {
    #[component]
    fn show(&mut self, ui: &mut Ui<'_>) {
        column().width(256.).show(ui, |ui| {
            self.presets.show(ui, &mut self.eq, 256.);
            gain(ui, "Preamp", &mut self.eq.preamp, 256.);
        });
    }
}

#[test]
fn named_curves_survive_restart_and_delete_does_not_change_audio() {
    let dir = tempfile::tempdir().unwrap();
    let open = || {
        let store = Preferences::new(&AppDirectories::isolated(dir.path(), dir.path()));
        let presets = Presets::load(store);
        TreeTester::with_viewport(
            Harness {
                presets,
                eq: Equalizer::default(),
            },
            Size::new(272., 540.),
        )
    };
    let mut app = open();
    app.frame();
    let before = app.find("Preamp").unwrap();
    let custom = Equalizer {
        enabled: false,
        preamp: -4,
        bands: [2, 1, 0, 0, 0, 1, 2, 2, 1, 1],
    };
    app.view_mut().eq = custom;
    app.source.request_rebuild();
    app.frame();
    assert_eq!(before.bounds, app.find("Preamp").unwrap().bounds);
    app.click("Save preset…");
    app.click("Preset name");
    app.type_text("  Studio  ");
    app.click("Save");
    assert_eq!(app.view().eq, custom);
    assert_eq!(app.view().presets.saved[0].name, "Studio");
    drop(app);

    let mut app = open();
    app.click("Equalizer preset");
    app.click("Studio");
    let active = Equalizer {
        enabled: true,
        ..custom
    };
    assert_eq!(app.view().eq, active);
    app.click("Delete preset…");
    app.click("Cancel");
    assert_eq!(app.view().presets.saved.len(), 1);
    app.view_mut().eq.preamp = -8;
    app.source.request_rebuild();
    app.frame();
    app.click("Save preset…");
    app.click("Preset name");
    app.type_text("studio");
    app.click("Replace");
    assert_eq!(app.view().presets.saved.len(), 1);
    assert_eq!(app.view().presets.saved[0].preamp, -8);
    app.click("Delete preset…");
    app.click("Delete");
    assert_eq!(
        app.view().eq,
        Equalizer {
            preamp: -8,
            ..active
        }
    );
    drop(app);
    assert!(open().view().presets.saved.is_empty());
}

#[test]
fn invalid_presets_cannot_shadow_builtins_or_load_unsafe_gains() {
    let dir = tempfile::tempdir().unwrap();
    let store = Preferences::new(&AppDirectories::isolated(dir.path(), dir.path()));
    let bad = [
        ("Flat", 1),
        ("CUSTOM", 2),
        ("", 2),
        ("Loud", 13),
        ("Valid", 3),
        ("valid", 2),
        ("Duplicate", 3),
        ("Zero", 0),
    ]
    .map(|(name, preamp)| Preset {
        name: name.to_string(),
        preamp,
        bands: [0; 10],
    });
    store.set(KEY, &bad).unwrap();
    let library = Presets::load(store);
    assert_eq!(library.saved.len(), 1);
    assert_eq!(library.saved[0].name, "Valid");
}
