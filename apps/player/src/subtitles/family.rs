//! Keep one immutable system font list for all windows. The preferences store
//! names, never the machine-specific ordering or font files.
use serde::{Deserialize, Deserializer, Serialize};
use std::sync::{Once, OnceLock};

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub(crate) struct Family(Option<&'static str>);

static NAMES: OnceLock<Vec<String>> = OnceLock::new();

fn available() -> &'static [String] {
    NAMES.get_or_init(|| {
        let mut fonts = fontique::Collection::new(Default::default());
        let mut names: Vec<_> = fonts
            .family_names()
            .filter(|name| allowed(name))
            .map(str::to_owned)
            .collect();
        names.sort_by_cached_key(|s| s.to_lowercase());
        names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        names
    })
}

// Family names go in ASS override blocks. Keep syntax, vertical writing
// prefixes and control characters out even for user-installed fonts.
fn allowed(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 256
        && name.trim() == name
        && !name.starts_with('@')
        && !name.contains(['{', '}', '\\', ','])
        && !name.chars().any(char::is_control)
}

impl Family {
    pub fn name(self) -> Option<&'static str> {
        self.0
    }

    pub fn options() -> Option<impl Iterator<Item = Self>> {
        static SCAN: Once = Once::new();
        if NAMES.get().is_none() {
            SCAN.call_once(|| {
                if std::thread::Builder::new()
                    .name("player-fonts".into())
                    .spawn(available)
                    .is_err()
                {
                    let _ = NAMES.set(Vec::new());
                }
            });
        }
        Some(NAMES.get()?.iter().map(|name| Self(Some(name))))
    }
}

impl<'de> Deserialize<'de> for Family {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let Some(name) = Option::<String>::deserialize(d)? else {
            return Ok(Self::default());
        };
        Ok(Self(
            available()
                .iter()
                .find(|font| **font == name)
                .map(String::as_str),
        ))
    }
}

#[test]
fn system_names_roundtrip_and_untrusted_names_fall_back() {
    for name in [
        "",
        "@Vertical",
        "Injected\nStyle: test",
        "Bad{font}",
        r"font\b1",
        "a,b",
    ] {
        assert!(!allowed(name));
    }
    let unknown: Family = serde_json::from_str(r#""no such font {42}""#).unwrap();
    assert_eq!(unknown.name(), None);
    for family in Family::options().unwrap() {
        let name = serde_json::to_string(&family).unwrap();
        assert_eq!(
            serde_json::from_str::<Family>(&name).unwrap().name(),
            family.name()
        );
    }
}
