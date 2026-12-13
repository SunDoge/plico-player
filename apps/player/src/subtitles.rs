mod family;
pub(crate) use family::Family;
mod timing;
use plico::Bitmap;
pub(crate) use timing::{Mark, Timing};

pub(crate) type Charset = Option<&'static encoding_rs::Encoding>;

#[derive(Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub(crate) enum Ink {
    #[default]
    White,
    Yellow,
    Cyan,
    Mint,
}

impl Ink {
    pub fn rgb(self) -> u32 {
        match self {
            Self::White => 0xffffff,
            Self::Yellow => 0xffdf58,
            Self::Cyan => 0x79eaff,
            Self::Mint => 0x95ffbc,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub(crate) enum Backdrop {
    #[default]
    Box,
    Dim,
    Outline,
    Heavy,
    None,
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct Style {
    pub scale: u16,
    pub lift: u16,
    pub ink: Ink,
    pub family: Family,
    pub bold: bool,
    pub backdrop: Backdrop,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            scale: 100,
            lift: 0,
            ink: Ink::White,
            family: Family::default(),
            bold: true,
            backdrop: Backdrop::Box,
        }
    }
}

/// Keep the original flat primary fields in saved settings. A missing
/// secondary style follows the primary, except for its bottom offset.
#[derive(Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Styles {
    #[serde(flatten)]
    pub primary: Style,
    pub secondary: Option<Style>,
}

impl Styles {
    pub fn for_lane(self, lane: Lane) -> Style {
        match lane {
            Lane::Primary => self.primary,
            Lane::Secondary => self.secondary.unwrap_or(Style {
                lift: 0,
                ..self.primary
            }),
        }
    }
}

impl From<Style> for Styles {
    fn from(primary: Style) -> Self {
        Self {
            primary,
            secondary: None,
        }
    }
}

pub(crate) struct Run {
    pub offset: [i32; 2],
    pub bitmap: Bitmap,
}

pub(crate) struct Layer {
    pub size: [u32; 2],
    pub runs: Vec<Run>,
    pub bitmap_layout: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Attachment {
    pub lane: Lane,
    pub file: std::path::PathBuf,
}

impl Attachment {
    pub fn primary(file: std::path::PathBuf) -> Self {
        Self {
            lane: Lane::Primary,
            file,
        }
    }
}

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize,
)]
pub(crate) enum Lane {
    #[default]
    Primary,
    Secondary,
}

impl Lane {
    pub fn other(self) -> Self {
        match self {
            Self::Primary => Self::Secondary,
            Self::Secondary => Self::Primary,
        }
    }
}

#[derive(Clone, Default)]
pub(crate) struct Subtitle {
    pub revision: u64,
    pub track: Option<usize>,
    pub timing: Timing,
    pub caption: Option<std::sync::Arc<str>>,
    pub plain_video: bool,
    pub styled: Option<std::sync::Arc<Layer>>,
}
