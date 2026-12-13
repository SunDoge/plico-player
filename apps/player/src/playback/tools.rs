use std::time::Duration;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Aspect {
    #[default]
    Original,
    Wide,
    Classic,
    Cinema,
    Square,
    Portrait,
}

impl Aspect {
    pub fn ratio(self) -> Option<f64> {
        match self {
            Self::Original => None,
            Self::Wide => Some(16. / 9.),
            Self::Classic => Some(4. / 3.),
            Self::Cinema => Some(2.35),
            Self::Square => Some(1.),
            Self::Portrait => Some(9. / 16.),
        }
    }
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum ToneMap {
    #[default]
    Auto,
    Bt2390 = 1,
    Reinhard = 2,
    Hable = 3,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct VideoSettings {
    pub tone_map: ToneMap,
    pub zoom: super::Zoom,
    pub aspect: Aspect,
    pub crop: Aspect,
    pub selection: super::crop::Selection,
    pub turns: u8,
    pub mirror: bool,
    pub flip: bool,
    pub color: ColorControls,
}

/// Signed offsets from neutral, in percent except for hue (degrees).
#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ColorControls {
    pub brightness: i16,
    pub contrast: i16,
    pub saturation: i16,
    pub hue: i16,
    pub gamma: i16,
    pub temperature: i16,
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Loop {
    #[default]
    Off,
    Start(Duration),
    Range(Duration, Duration),
}

impl Loop {
    pub fn mark(self, at: Duration) -> Self {
        match self {
            Self::Off => Self::Start(at),
            Self::Start(a) if at > a => Self::Range(a, at),
            Self::Start(_) => Self::Start(at),
            Self::Range(..) => Self::Off,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum VideoTool {
    Frame(bool),
    VideoSettings(VideoSettings),
    Mark,
    ClearLoop,
}
