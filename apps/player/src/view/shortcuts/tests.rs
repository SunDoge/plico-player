use super::*;
use plico::KeyPhase;
use plico_tree::{Size, TreeTester};

#[test]
fn keys_do_not_conflict_and_aliases_respect_modifiers_and_repeats() {
    let mut labels = std::collections::HashMap::new();
    for (_, rows) in GROUPS {
        for Binding(_, command, bindings) in *rows {
            for binding in *bindings {
                let previous = labels.insert(binding.label(), *command);
                assert!(previous.is_none_or(|old| old == *command), "{binding:?}");
            }
        }
    }
    let primary = if cfg!(target_os = "macos") {
        Modifiers::META
    } else {
        Modifiers::CONTROL
    };
    let mut plus = KeyEvent::logical(KeyPhase::Down, "+", primary | Modifiers::SHIFT);
    plus.key_without_modifiers = "=".into();
    assert_eq!(resolve(&plus), Some(Zoom(1)));
    for (name, modifiers, expected, repeat) in [
        (" ", Modifiers::empty(), Toggle, false),
        ("Space", Modifiers::empty(), Toggle, false),
        ("0", Modifiers::empty(), Normal, false),
        ("l", primary, EditLoop, false),
        ("l", Modifiers::SHIFT, LoopChapter, false),
        ("j", primary | Modifiers::SHIFT, CopyTime, false),
        ("y", primary | Modifiers::SHIFT, CopySubtitle, false),
        ("5", Modifiers::empty(), SeekPercent(50), false),
        ("1", primary, Resize(SizeMode::Actual), false),
        ("ArrowRight", Modifiers::empty(), Seek(true), true),
        ("ArrowRight", Modifiers::SHIFT, Cue(true), false),
        ("ArrowRight", primary, Chapter(true), false),
        ("ArrowLeft", Modifiers::ALT, Retrace(false), false),
        ("ArrowRight", Modifiers::ALT, Retrace(true), false),
        ("s", Modifiers::empty(), Subtitle, false),
        ("d", Modifiers::empty(), ToggleDanmaku, false),
        ("d", primary, Danmaku, false),
        ("s", primary, Save, false),
        ("s", primary | Modifiers::SHIFT, Shuffle, false),
        ("-", Modifiers::empty(), SubtitleSize(-1), true),
        ("=", Modifiers::empty(), SubtitleSize(1), true),
        ("+", Modifiers::SHIFT, SubtitleSize(1), true),
        ("\\", Modifiers::empty(), SubtitleSize(0), false),
        ("x", Modifiers::empty(), SubtitleDelay(100), true),
        ("F1", Modifiers::empty(), Help, false),
        ("t", primary, AlwaysOnTop, false),
        (
            "r",
            primary | Modifiers::SHIFT,
            File(location::Operation::Reveal),
            false,
        ),
        (
            "c",
            primary | Modifiers::SHIFT,
            File(location::Operation::Copy),
            false,
        ),
        ("m", primary | Modifiers::SHIFT, Maximize, false),
    ] {
        let mut event = KeyEvent::logical(KeyPhase::Down, name, modifiers);
        assert_eq!(resolve(&event), Some(expected));
        event.repeat = true;
        assert_eq!(resolve(&event), repeat.then_some(expected));
        event.repeat = false;
        event.synthetic = true;
        assert_eq!(resolve(&event), None);
    }
}

#[test]
fn help_search_is_focused_and_does_not_trigger_player_shortcuts() {
    let mut app = TreeTester::with_viewport(PlayerView::default(), Size::new(390., 300.));
    app.press_key("F1");
    assert!(app.has_text("Play or pause"));
    app.type_text("frame");
    assert_eq!(app.view().shortcut_search.as_deref(), Some("frame"));
    assert!(app.has_text("Next frame"));
    assert!(!app.has_text("Play or pause"));
    app.press_key("f");
    assert!(!app.view().fullscreen);
    app.press_key("Escape");
    assert!(app.view().shortcut_search.is_none());
    app.press_key("h");
    assert!(app.view().panel == Some(Panel::Recent));
    app.press_key("Escape");
    app.view_mut().apply(Action::Panel(Panel::Settings));
    app.resize(960, 620);
    app.frame();
    app.click("Shortcuts · F1");
    app.type_text("not-a-real-shortcut");
    assert!(app.has_text("No matching shortcuts"));
    app.click("Done");
    assert!(app.view().shortcut_search.is_none());
    assert!(app.view().panel == Some(Panel::Settings));
}

#[test]
fn remapping_conflicts_repeat_and_reclaiming_a_released_key() {
    let event = |key| KeyEvent::logical(KeyPhase::Down, key, Modifiers::empty());
    let original = Keymap::default();
    assert!(original.change(Mute, Some(&event("F1"))).is_err());
    assert!(original.change(Mute, Some(&event("Escape"))).is_err());
    assert!(original.change(Mute, Some(&event(" "))).is_err());
    assert!(original.change(Help, Some(&event("q"))).is_err());
    let map = original.change(Volume(true), Some(&event("q"))).unwrap();
    let mut held = event("Q");
    held.repeat = true;
    assert_eq!(map.lookup(&held), Some(Volume(true)));
    assert!(map.change(Toggle, Some(&held)).is_err());
    assert_eq!(map.lookup(&event("ArrowUp")), None);
    let map = map.change(Toggle, Some(&event("ArrowUp"))).unwrap();
    assert!(map.change(Volume(true), None).is_err());
    assert_eq!(map.lookup(&event("ArrowUp")), Some(Toggle));
    assert_eq!(map.lookup(&event("Space")), None);
    assert_eq!(map.lookup(&event(" ")), None);
}

#[test]
fn editing_a_shortcut_survives_restart_and_can_restore_default() {
    use plico_platform::{app_dirs::AppDirectories, preferences::Preferences};
    let temp = tempfile::tempdir().unwrap();
    let dirs = AppDirectories::isolated(temp.path(), temp.path());
    let store = Preferences::new(&dirs);
    let mut player = PlayerView::default();
    player.key_store = Some(store.clone());
    let mut app = TreeTester::with_viewport(player, Size::new(390., 300.));
    app.press_key("F1");
    app.type_text("mute");
    app.click("Change Mute or unmute");
    app.press_key("f");
    assert!(app.has_text("Already assigned to Fullscreen."));
    let before = app.find("Save").unwrap().bounds;
    app.press_key("q");
    assert!(app.has_text("Record shortcut: Q"));
    assert_eq!(app.find("Save").unwrap().bounds, before);
    app.click("Save");
    assert!(app.view().key_editor.is_none());
    let event = |key| KeyEvent::logical(KeyPhase::Down, key, Modifiers::empty());
    let saved = Keymap::load(&store);
    assert_eq!(saved.lookup(&event("m")), None);
    assert_eq!(saved.lookup(&event("q")), Some(Mute));
    app.click("Reset all");
    app.click("Cancel");
    app.click("Change Mute or unmute");
    app.press_key("w");
    app.press_key("Escape");
    assert!(app.view().key_editor.is_none());
    assert_eq!(app.view().keymap.lookup(&event("q")), Some(Mute));
    app.click("Change Mute or unmute");
    app.click("Default");
    app.click("Save");
    let restored = Keymap::load(&store);
    assert_eq!(restored.lookup(&event("m")), Some(Mute));
    assert_eq!(restored.lookup(&event("q")), None);
    app.click("Change Mute or unmute");
    app.press_key("q");
    app.click("Save");
    app.click("Reset all");
    app.click("Reset shortcuts");
    assert!(!Keymap::load(&store).customized());
    assert!(app.find("Reset all").is_none());
}

#[test]
fn dedicated_transport_keys_prefer_physical_codes_and_only_seek_repeats() {
    let map = Keymap::default();
    for (name, expected) in [
        ("MediaPlayPause", Toggle),
        ("MediaPlay", SetPlaying(true)),
        ("MediaPause", SetPlaying(false)),
        ("MediaStop", Stop),
        ("MediaTrackNext", Skip(true)),
        ("MediaTrackPrevious", Skip(false)),
        ("MediaRewind", Seek(false)),
        ("MediaFastForward", Seek(true)),
    ] {
        let mut key = KeyEvent::logical(KeyPhase::Down, name, Modifiers::empty());
        assert_eq!(map.lookup(&key), Some(expected));
        key.code = name.into();
        key.key = "Unidentified".into();
        key.key_without_modifiers.clear();
        assert_eq!(map.lookup(&key), Some(expected));
        key.repeat = true;
        assert_eq!(
            map.lookup(&key),
            matches!(expected, Seek(_)).then_some(expected)
        );
        key.repeat = false;
        key.phase = KeyPhase::Up;
        assert_eq!(map.lookup(&key), None);
        key.phase = KeyPhase::Down;
        key.synthetic = true;
        assert_eq!(map.lookup(&key), None);
    }
    let mut combined = KeyEvent::logical(KeyPhase::Down, "MediaPlay", Modifiers::empty());
    combined.code = "MediaPlayPause".into();
    assert_eq!(map.lookup(&combined), Some(Toggle));
    combined.modifiers = Modifiers::SHIFT;
    assert_eq!(map.lookup(&combined), None);
}

#[test]
fn saved_digits_override_percentage_defaults_until_released() {
    use plico_platform::{app_dirs::AppDirectories, preferences::Preferences};
    let temp = tempfile::tempdir().unwrap();
    let store = Preferences::new(&AppDirectories::isolated(temp.path(), temp.path()));
    let event = KeyEvent::logical(KeyPhase::Down, "5", Modifiers::empty());
    Keymap::default()
        .change(Mute, Some(&event))
        .unwrap()
        .persist(&store)
        .unwrap();
    let map = Keymap::load(&store);
    assert_eq!(map.lookup(&event), Some(Mute));
    let half = map::bindings().find(|b| b.1 == SeekPercent(50)).unwrap();
    assert!(map.keys(half).is_empty());
    assert_eq!(
        map.change(Mute, None).unwrap().lookup(&event),
        Some(SeekPercent(50))
    );
}
