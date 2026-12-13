//! Language preferences shared by the media reader and settings panel.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum Language {
    Arabic,
    Chinese,
    Simplified,
    Traditional,
    Dutch,
    English,
    French,
    German,
    Hindi,
    Italian,
    Japanese,
    Korean,
    Portuguese,
    Russian,
    Spanish,
    Thai,
    Vietnamese,
    #[default]
    #[serde(other)]
    Automatic,
}

impl Language {
    pub const OPTIONS: &'static [(Self, &'static str)] = &[
        (Self::Automatic, "Automatic"),
        (Self::Arabic, "Arabic"),
        (Self::Chinese, "Chinese"),
        (Self::Dutch, "Dutch"),
        (Self::English, "English"),
        (Self::French, "French"),
        (Self::German, "German"),
        (Self::Hindi, "Hindi"),
        (Self::Italian, "Italian"),
        (Self::Japanese, "Japanese"),
        (Self::Korean, "Korean"),
        (Self::Portuguese, "Portuguese"),
        (Self::Russian, "Russian"),
        (Self::Spanish, "Spanish"),
        (Self::Thai, "Thai"),
        (Self::Vietnamese, "Vietnamese"),
        (Self::Simplified, "Chinese (Simplified)"),
        (Self::Traditional, "Chinese (Traditional)"),
    ];

    // Chinese script variants only apply to written subtitles.
    pub const AUDIO_OPTIONS: &'static [(Self, &'static str)] =
        Self::OPTIONS.split_at(Self::OPTIONS.len() - 2).0;

    pub fn parse(tags: &str) -> Option<Self> {
        tags.split('.').find_map(|tag| {
            let tag = tag.to_ascii_lowercase();
            let mut parts = tag.split(['-', '_']);
            Some(match parts.next()? {
                "ar" | "ara" => Self::Arabic,
                "zh" | "zho" | "chi" => {
                    let mut lang = Self::Chinese;
                    for part in parts {
                        match part {
                            "hans" => return Some(Self::Simplified),
                            "hant" => return Some(Self::Traditional),
                            "cn" | "sg" => lang = Self::Simplified,
                            "tw" | "hk" | "mo" => lang = Self::Traditional,
                            _ => {}
                        }
                    }
                    lang
                }
                "chs" | "简中" | "简体" => Self::Simplified,
                "cht" | "繁中" | "繁体" => Self::Traditional,
                "nl" | "nld" | "dut" => Self::Dutch,
                "en" | "eng" => Self::English,
                "fr" | "fra" | "fre" => Self::French,
                "de" | "deu" | "ger" => Self::German,
                "hi" | "hin" => Self::Hindi,
                "it" | "ita" => Self::Italian,
                "ja" | "jpn" => Self::Japanese,
                "ko" | "kor" => Self::Korean,
                "pt" | "por" => Self::Portuguese,
                "ru" | "rus" => Self::Russian,
                "es" | "spa" => Self::Spanish,
                "th" | "tha" => Self::Thai,
                "vi" | "vie" => Self::Vietnamese,
                _ => return None,
            })
        })
    }

    /// A generic Chinese tag is a fallback for a script-specific request,
    /// but an explicit opposite script isn't.
    pub fn rank(self, candidate: Option<Self>) -> Option<u8> {
        let candidate = candidate?;
        match (self, candidate) {
            (Self::Automatic, _) => None,
            (a, b) if a == b => Some(0),
            (Self::Chinese, Self::Simplified | Self::Traditional) => Some(0),
            (Self::Simplified | Self::Traditional, Self::Chinese) => Some(1),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct Languages {
    pub audio: Language,
    pub subtitles: Option<Language>,
    pub secondary: Option<Language>,
}

impl Default for Languages {
    fn default() -> Self {
        Self {
            audio: Language::Automatic,
            subtitles: Some(Language::Automatic),
            secondary: None,
        }
    }
}

#[test]
fn tags_and_script_fallback() {
    use Language::*;
    for (tag, expected) in [
        ("jpn", Japanese),
        ("JA-jp", Japanese),
        ("eng.forced", English),
        ("sdh.pt_BR", Portuguese),
        ("chi", Chinese),
        ("zh-Hant-CN", Traditional),
        ("zh_tw", Traditional),
        ("简中", Simplified),
        ("ZH-hans", Simplified),
    ] {
        assert_eq!(Language::parse(tag), Some(expected));
    }
    assert_eq!(Language::parse("und.forced"), None);
    assert_eq!(Traditional.rank(Some(Simplified)), None);
    assert_eq!(Traditional.rank(Some(Chinese)), Some(1));
    assert_eq!(Chinese.rank(Some(Traditional)), Some(0));
}
