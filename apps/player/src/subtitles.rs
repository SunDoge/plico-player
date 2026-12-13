use plico::Bitmap;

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
    pub backdrop: Backdrop,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            scale: 100,
            lift: 0,
            ink: Ink::White,
            backdrop: Backdrop::Box,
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

#[derive(Clone, Debug, PartialEq, Eq)]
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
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
    pub delay_ms: i32,
    pub caption: Option<std::sync::Arc<str>>,
    pub plain_video: bool,
    pub styled: Option<std::sync::Arc<Layer>>,
}

impl Subtitle {
    const LIMIT_MS: i32 = 60_000;

    /// Align the original cue, independent of any previous delay. Round toward
    /// the past so that a paused frame never lands just before the cue.
    pub(crate) fn sync_offset(at: std::time::Duration, start: std::time::Duration) -> Option<i32> {
        let nanos = at.as_nanos() as i128 - start.as_nanos() as i128;
        let ms = i32::try_from(nanos.div_euclid(1_000_000)).ok()?;
        (-Self::LIMIT_MS..=Self::LIMIT_MS)
            .contains(&ms)
            .then_some(ms)
    }

    pub(crate) fn adjusted_delay(&self, delta: Option<i32>) -> i32 {
        delta.map_or(0, |ms| {
            self.delay_ms
                .saturating_add(ms)
                .clamp(-Self::LIMIT_MS, Self::LIMIT_MS)
        })
    }
}
