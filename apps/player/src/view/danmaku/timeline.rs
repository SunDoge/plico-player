use std::sync::Arc;
use unicode_width::UnicodeWidthStr;

pub(super) const ROWS: usize = 12;
pub(super) const ROW_HEIGHT: f64 = 0.8 / ROWS as f64;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Pace {
    Slow,
    #[default]
    Normal,
    Fast,
}

impl Pace {
    fn travel(self) -> f64 {
        match self {
            Self::Slow => 10.,
            Self::Normal => 7.,
            Self::Fast => 5.,
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Area {
    Third,
    Half,
    #[default]
    Full,
}

impl Area {
    fn rows(self) -> usize {
        match self {
            Self::Third => ROWS / 3,
            Self::Half => ROWS / 2,
            Self::Full => ROWS,
        }
    }
}

const FIXED: f64 = 4.;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Scroll,
    Reverse,
    Top,
    Bottom,
}
#[derive(Clone)]
pub(super) struct Comment {
    pub start: f64,
    pub text: Arc<str>,
    pub color: [u8; 3],
    pub size: f64,
    pub mode: Mode,
    pace: Pace,
    pub row: usize,
    width: f64,
}

impl Comment {
    fn parse(n: roxmltree::Node<'_, '_>) -> Option<Self> {
        let mut p = n.attribute("p")?.split(',');
        let start: f64 = p.next()?.parse().ok()?;
        if !start.is_finite() || start < 0. {
            return None;
        }
        let mode = match p.next()? {
            "1" | "2" | "3" => Mode::Scroll,
            "4" => Mode::Bottom,
            "5" => Mode::Top,
            "6" => Mode::Reverse,
            _ => return None,
        };
        let size = p.next()?.parse::<u16>().ok()?.clamp(16, 32) as f64;
        let [_, r, g, b] = p.next()?.parse::<u32>().ok()?.to_be_bytes();
        let raw = n.text()?.trim();
        if raw.is_empty() || raw.len() > 1024 {
            return None;
        }
        let text = raw.replace(['\n', '\r', '\t'], " ");
        let width = ((text.width() as f64 * 0.62 + 0.5) * size / 1280.).min(0.96);
        Some(Self {
            start,
            text: text.into(),
            color: [r, g, b],
            size,
            mode,
            pace: Pace::default(),
            row: 0,
            width,
        })
    }

    fn duration(&self, width: f64) -> f64 {
        match self.mode {
            Mode::Top | Mode::Bottom => FIXED,
            Mode::Scroll | Mode::Reverse => self.pace.travel() * (1. + width),
        }
    }

    // Every comment travels at the same horizontal speed regardless of width.
    pub fn x(&self, now: f64, width: f64) -> Option<f64> {
        let t = now - self.start;
        if t < 0. || t >= self.duration(width) {
            return None;
        }
        match self.mode {
            Mode::Top | Mode::Bottom => Some((1. - width) * 0.5),
            Mode::Scroll => Some(1. - t / self.pace.travel()),
            Mode::Reverse => Some(t / self.pace.travel() - width),
        }
    }

    pub fn center_y(&self) -> f64 {
        0.07 + ROW_HEIGHT * (self.row as f64 + 0.5)
    }

    pub fn edge(&self) -> u8 {
        if self.color.map(u16::from).into_iter().sum::<u16>() < 180 {
            255
        } else {
            0
        }
    }

    pub fn width(&self) -> f64 {
        self.width
    }
    fn clear_at(&self, next: Mode) -> f64 {
        self.start
            + match self.mode {
                Mode::Top | Mode::Bottom => FIXED,
                mode if mode == next => self.pace.travel() * self.width + 0.12,
                _ => self.pace.travel() * (1. + self.width) + 0.12,
            }
    }
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct Filter {
    pub area: Area,
    pub pace: Pace,
    pub hide_moving: bool,
    pub hide_top: bool,
    pub hide_bottom: bool,
    pub keywords: String,
}

pub(super) struct Track {
    pub xml: Arc<str>,
    original: Arc<[Comment]>,
    pub filter: Filter,
    items: Vec<Comment>,
}
impl Track {
    pub fn parse(xml: &str) -> Result<Self, &'static str> {
        let doc = roxmltree::Document::parse_with_options(
            xml,
            roxmltree::ParsingOptions {
                nodes_limit: 250_000,
                ..Default::default()
            },
        )
        .map_err(|_| "Invalid danmaku XML.")?;
        let root = doc.root_element();
        if !root.has_tag_name("i") {
            return Err("Expected Bilibili XML.");
        }
        let mut items: Vec<_> = root
            .children()
            .filter(|n| n.has_tag_name("d"))
            .filter_map(Comment::parse)
            .collect();
        items.sort_by(|a, b| a.start.total_cmp(&b.start));
        if items.is_empty() {
            return Err("No supported danmaku in this XML.");
        }
        Ok(Self::place(xml.into(), items.into(), Filter::default()))
    }

    pub fn filtered(&self, filter: Filter) -> Self {
        Self::place(self.xml.clone(), self.original.clone(), filter)
    }

    fn place(xml: Arc<str>, original: Arc<[Comment]>, filter: Filter) -> Self {
        let words: Vec<_> = filter
            .keywords
            .split([',', '，'])
            .map(str::trim)
            .filter(|word| !word.is_empty())
            .map(str::to_lowercase)
            .collect();
        let rows = filter.area.rows();
        let mut placed: Vec<Comment> = Vec::new();
        let mut last: [Option<usize>; ROWS] = [None; ROWS];
        // Suppress identical bursts before they use up every lane.
        let mut recent = std::collections::HashMap::new();
        for c in original.iter() {
            if match c.mode {
                Mode::Scroll | Mode::Reverse => filter.hide_moving,
                Mode::Top => filter.hide_top,
                Mode::Bottom => filter.hide_bottom,
            } {
                continue;
            }
            if !words.is_empty() {
                let text = c.text.to_lowercase();
                if words.iter().any(|word| text.contains(word)) {
                    continue;
                }
            }
            if recent
                .get(&c.text)
                .is_some_and(|&start: &f64| c.start - start < 5.)
            {
                continue;
            }
            let Some(row) = (0..rows)
                .map(|r| {
                    if c.mode == Mode::Bottom {
                        rows - 1 - r
                    } else {
                        r
                    }
                })
                .find(|&r| last[r].is_none_or(|i| placed[i].clear_at(c.mode) <= c.start))
            else {
                continue;
            };
            let mut c = c.clone();
            c.row = row;
            c.pace = filter.pace;
            recent.insert(c.text.clone(), c.start);
            last[row] = Some(placed.len());
            placed.push(c);
        }
        Self {
            xml,
            original,
            filter,
            items: placed,
        }
    }
    pub fn len(&self) -> usize {
        self.items.len()
    }
    pub fn window(&self, at: f64) -> &[Comment] {
        let earliest = at - 2. * self.filter.pace.travel();
        let first = self.items.partition_point(|c| c.start < earliest);
        let end = self.items.partition_point(|c| c.start <= at);
        &self.items[first..end]
    }
}

mod export;
