use serde::{Deserialize, Serialize};

/// Hundredths of normal speed. Keep equality exact for menus and settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(from = "SavedSpeed")]
pub(crate) struct Speed(u16);

#[derive(Deserialize)]
#[serde(untagged)]
enum SavedSpeed {
    Hundredths(u16),
    Legacy(String),
}

impl From<SavedSpeed> for Speed {
    fn from(value: SavedSpeed) -> Self {
        match value {
            SavedSpeed::Hundredths(v) if (Self::MIN.0..=Self::MAX.0).contains(&v) => Self(v),
            SavedSpeed::Hundredths(_) => Self::NORMAL,
            SavedSpeed::Legacy(name) => match name.as_str() {
                "Half" => Self::HALF,
                "Slow" => Self(75),
                "Fast" => Self(125),
                "Faster" => Self::FASTER,
                "Double" => Self::DOUBLE,
                _ => Self::NORMAL,
            },
        }
    }
}

impl Default for Speed {
    fn default() -> Self {
        Self::NORMAL
    }
}

impl Speed {
    pub const MIN: Self = Self(25);
    pub const HALF: Self = Self(50);
    pub const NORMAL: Self = Self(100);
    pub const FASTER: Self = Self(150);
    pub const DOUBLE: Self = Self(200);
    pub const TRIPLE: Self = Self(300);
    pub const MAX: Self = Self(400);

    pub const PRESETS: [(Self, &'static str); 6] = [
        (Self::HALF, "0.5×"),
        (Self(75), "0.75×"),
        (Self::NORMAL, "1×"),
        (Self(125), "1.25×"),
        (Self::FASTER, "1.5×"),
        (Self::DOUBLE, "2×"),
    ];

    pub fn from_factor(value: f64) -> Option<Self> {
        (Self::MIN.factor()..=Self::MAX.factor())
            .contains(&value)
            .then(|| Self((value * 100.).round() as u16))
    }

    pub fn factor(self) -> f64 {
        f64::from(self.0) / 100.
    }

    pub fn label(self) -> String {
        format!("{}×", self.factor())
    }

    pub fn step(self, faster: bool) -> Self {
        const STOPS: [u16; 11] = [25, 50, 75, 100, 125, 150, 175, 200, 250, 300, 400];
        if faster {
            Self(
                STOPS
                    .into_iter()
                    .find(|n| *n > self.0)
                    .unwrap_or(Self::MAX.0),
            )
        } else {
            Self(
                STOPS
                    .into_iter()
                    .rfind(|n| *n < self.0)
                    .unwrap_or(Self::MIN.0),
            )
        }
    }
}

#[test]
fn arbitrary_speeds_step_to_neighbors_and_reject_invalid_input() {
    for rate in [f64::NAN, f64::INFINITY, -1., 0., 0.24, 4.01] {
        assert_eq!(Speed::from_factor(rate), None);
    }
    let custom = Speed::from_factor(1.367).unwrap();
    assert_eq!(custom.label(), "1.37×");
    assert_eq!(custom.step(true), Speed::FASTER);
    assert_eq!(custom.step(false).factor(), 1.25);
    assert_eq!(Speed::MIN.step(false), Speed::MIN);
    assert_eq!(Speed::MAX.step(true), Speed::MAX);
    assert_eq!(
        Speed::from(SavedSpeed::Legacy("Fast".into())).factor(),
        1.25
    );
    assert_eq!(Speed::from(SavedSpeed::Hundredths(0)), Speed::NORMAL);
}
