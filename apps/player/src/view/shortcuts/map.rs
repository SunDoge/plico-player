use super::*;
use plico_platform::preferences::Preferences;
use std::rc::Rc;

const KEY: &str = "keyboard-v1";

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Saved {
    command: Command,
    key: String,
    modifiers: Modifiers,
}

// Map user input onto the finite logical keys supported by Plico's static
// Shortcut API. Never intern strings from the preferences file.
fn canonical(name: &str) -> Option<&'static str> {
    const PRINTABLE: &str = r#"abcdefghijklmnopqrstuvwxyz0123456789-=[]\;',./`+"#;
    const NAMED: &str = "ArrowUp ArrowDown ArrowLeft ArrowRight PageUp PageDown Home End
        Delete Insert Backspace Enter Space F1 F2 F3 F4 F5 F6 F7 F8 F9 F10 F11 F12
        F13 F14 F15 F16 F17 F18 F19 F20 F21 F22 F23 F24";
    if name == " " {
        return Some("Space");
    }
    if let [ch] = name.as_bytes() {
        let index = PRINTABLE.find(char::from(ch.to_ascii_lowercase()))?;
        return Some(&PRINTABLE[index..index + 1]);
    }
    NAMED
        .split_ascii_whitespace()
        .find(|item| name.eq_ignore_ascii_case(item))
}

impl Saved {
    fn shortcut(&self) -> Option<Shortcut> {
        let key = canonical(&self.key)?;
        let binding = bindings().find(|b| b.1 == self.command)?;
        if !binding.editable() || self.modifiers.bits() & !Modifiers::all().bits() != 0 {
            return None;
        }
        let shortcut = Shortcut::new(key, self.modifiers);
        Some(if binding.2[0].repeating() == binding.2[0] {
            shortcut.repeating()
        } else {
            shortcut
        })
    }
}

pub(super) fn bindings() -> impl Iterator<Item = &'static Binding> {
    GROUPS.iter().flat_map(|(_, rows)| *rows)
}

impl Binding {
    pub(super) fn editable(&self) -> bool {
        !matches!(self.1, Help | Close)
    }
}

#[derive(Clone, Default)]
pub(in crate::view) struct Keymap {
    custom: Rc<Vec<(Saved, Shortcut)>>,
}

// The XKB logical name MediaPlay can also come from a combined play/pause
// key. Use the physical identity first, then fall back to the logical name.
// Keep these dedicated keys available when a typing shortcut is rebound.
fn media_key(event: &KeyEvent) -> Option<Command> {
    if event.phase != plico::KeyPhase::Down || event.synthetic || !event.modifiers.is_empty() {
        return None;
    }
    let command = |name: &str| {
        Some(match name {
            "MediaPlayPause" => Toggle,
            "MediaPlay" => SetPlaying(true),
            "MediaPause" => SetPlaying(false),
            "MediaStop" => Stop,
            "MediaTrackNext" => Skip(true),
            "MediaTrackPrevious" => Skip(false),
            "MediaFastForward" => Seek(true),
            "MediaRewind" => Seek(false),
            _ => return None,
        })
    };
    command(&event.code)
        .or_else(|| command(&event.key))
        .filter(|cmd| !event.repeat || matches!(cmd, Seek(_)))
}

impl Keymap {
    pub(super) fn customized(&self) -> bool {
        !self.custom.is_empty()
    }

    pub(in crate::view) fn load(store: &Preferences) -> Self {
        let mut map = Self::default();
        let entries: Vec<Saved> = store.get(KEY).unwrap_or_default();
        for entry in entries {
            if let Some(shortcut) = entry.shortcut()
                && map.custom(entry.command).is_none()
            {
                Rc::make_mut(&mut map.custom).push((entry, shortcut));
            }
        }
        // A new release may introduce a default binding that overlaps an
        // older override. Discard ambiguous sets instead of shadowing keys.
        if map
            .custom
            .iter()
            .any(|(saved, _)| map.conflict(saved.command).is_some())
        {
            return Self::default();
        }
        map
    }

    pub(in crate::view) fn persist(&self, store: &Preferences) -> Result<(), String> {
        let entries: Vec<_> = self.custom.iter().map(|(item, _)| item).collect();
        store.set(KEY, &entries).map_err(|error| error.to_string())
    }

    fn custom(&self, cmd: Command) -> Option<&Shortcut> {
        self.custom
            .iter()
            .find(|(item, _)| item.command == cmd)
            .map(|(_, s)| s)
    }

    pub(super) fn keys(&self, binding: &'static Binding) -> &[Shortcut] {
        if let Some(custom) = self.custom(binding.1) {
            return std::slice::from_ref(custom);
        }
        // Digit overrides saved before percentage seeking take precedence.
        if matches!(binding.1, SeekPercent(_))
            && self
                .custom
                .iter()
                .any(|(_, key)| key.repeating() == binding.2[0].repeating())
        {
            return &[];
        }
        binding.2
    }

    pub(in crate::view) fn label(&self, cmd: Command) -> String {
        self.custom(cmd)
            .copied()
            .unwrap_or_else(|| bindings().find(|b| b.1 == cmd).unwrap().2[0])
            .label()
    }

    pub(in crate::view) fn lookup(&self, event: &KeyEvent) -> Option<Command> {
        if let Some(command) = media_key(event) {
            return Some(command);
        }
        let normalized;
        let event = if event.key_without_modifiers == " "
            || (event.key_without_modifiers.is_empty() && event.key == " ")
        {
            normalized = KeyEvent {
                key_without_modifiers: "Space".into(),
                ..event.clone()
            };
            &normalized
        } else {
            event
        };
        self.custom
            .iter()
            .find(|(_, s)| s.matches(event))
            .map(|(item, _)| item.command)
            .or_else(|| resolve(event).filter(|cmd| self.custom(*cmd).is_none()))
    }

    fn conflict(&self, cmd: Command) -> Option<&'static str> {
        let binding = bindings().find(|b| b.1 == cmd)?;
        bindings()
            .find(|b| {
                b.1 != cmd
                    && self.keys(b).iter().any(|candidate| {
                        self.keys(binding)
                            .iter()
                            .any(|key| candidate.repeating() == key.repeating())
                    })
            })
            .map(|b| b.0)
    }

    pub(super) fn change(&self, cmd: Command, event: Option<&KeyEvent>) -> Result<Self, String> {
        let mut next = self.clone();
        let items = Rc::make_mut(&mut next.custom);
        items.retain(|(item, _)| item.command != cmd);
        if let Some(event) = event {
            let raw = match event.key_without_modifiers.as_str() {
                "" | "Unidentified" => &event.key,
                key => key,
            };
            let item = Saved {
                command: cmd,
                key: raw.to_owned(),
                modifiers: event.modifiers,
            };
            let shortcut = item
                .shortcut()
                .ok_or("Choose a letter, number, function or navigation key.")?;
            items.push((item, shortcut));
        }
        if let Some(other) = next.conflict(cmd) {
            return Err(format!("Already assigned to {other}."));
        }
        Ok(next)
    }
}
