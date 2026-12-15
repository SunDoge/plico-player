//! User-created local bookmarks are independent of automatic resume history.
use super::*;
use crate::preferences::Writer;
use plico_platform::preferences::Preferences;
use std::{collections::BTreeMap, path::Path, sync::Arc};

const KEY: &str = "bookmarks-v1";
type Library = BTreeMap<PathBuf, BTreeMap<Mark, String>>;

// Keep existing decimal keys for points. A range is a separate entry even
// when it starts at a saved point or shares its start with another loop.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize)]
#[serde(into = "String")]
struct Mark(u64, Option<u64>);

impl TryFrom<String> for Mark {
    type Error = &'static str;

    fn try_from(key: String) -> Result<Self, Self::Error> {
        let mut times = key
            .splitn(2, '-')
            .map(|s| s.parse().map_err(|_| "Invalid bookmark"));
        let start = times.next().ok_or("Missing time")??;
        let end = times.next().transpose()?;
        if end.is_some_and(|b| b <= start) {
            return Err("Invalid loop");
        }
        Ok(Self(start, end))
    }
}

impl From<Mark> for String {
    fn from(Mark(start, end): Mark) -> Self {
        match end {
            None => start.to_string(),
            Some(b) => format!("{start}-{b}"),
        }
    }
}

impl Mark {
    fn stamp(self) -> String {
        let time = |ms| jump::timestamp(Duration::from_millis(ms));
        match self.1 {
            None => time(self.0),
            Some(b) => format!("{} – {}", time(self.0), time(b)),
        }
    }

    fn active(state: &Snapshot) -> Option<Self> {
        let crate::playback::Loop::Range(a, b) = state.region else {
            return None;
        };
        let (a, b) = (a.as_millis() as u64, b.as_millis() as u64);
        (a < b).then_some(Self(a, Some(b)))
    }
}

#[derive(Default)]
pub(super) struct Bookmarks {
    files: Library,
    writer: Option<Writer<Library>>,
    current: Option<PathBuf>,
    pub ticks: Arc<[u64]>,
    rows: Vec<Mark>,
    editing: Option<(Mark, String, bool)>,
}

impl Bookmarks {
    pub fn from_store(store: Preferences) -> Self {
        // A malformed range must not discard other files' bookmarks.
        type Stored = BTreeMap<PathBuf, BTreeMap<String, String>>;
        let files = store
            .get::<Stored>(KEY)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(file, entries)| {
                let marks: BTreeMap<_, _> = entries
                    .into_iter()
                    .filter_map(|(key, label)| Some((Mark::try_from(key).ok()?, label)))
                    .collect();
                (!marks.is_empty()).then_some((file, marks))
            })
            .collect();
        Self {
            files,
            writer: Writer::new(store, KEY, Duration::from_millis(150)),
            ..Self::default()
        }
    }

    pub fn open(&mut self, path: &Path) {
        self.editing = None;
        self.current =
            (path.is_absolute() && path.to_str().is_some() && !crate::media::is_url(path))
                .then(|| path.to_owned());
        self.update_ticks();
    }

    // Locate changes one occurrence. Other entries can still use the old
    // path, so retain those marks and prefer labels already at the destination.
    pub fn copy_to(&mut self, target: &Path) {
        let Some(old) = self.current.as_deref() else {
            return;
        };
        if old == target || !target.is_absolute() || target.to_str().is_none() {
            return;
        }
        let Some(marks) = self.files.get(old).cloned() else {
            return;
        };
        let dest = self.files.entry(target.to_owned()).or_default();
        let before = dest.len();
        for (mark, label) in marks {
            dest.entry(mark).or_insert(label);
        }
        if dest.len() != before
            && let Some(writer) = &self.writer
        {
            writer.save(self.files.clone());
        }
    }

    fn update_ticks(&mut self) {
        self.rows = self
            .current
            .as_ref()
            .and_then(|p| self.files.get(p))
            .map(|marks| marks.keys().copied().collect())
            .unwrap_or_default();
        let mut ticks: Vec<_> = self.rows.iter().map(|mark| mark.0).collect();
        ticks.dedup();
        self.ticks = ticks.into();
    }

    pub fn cancel_edit(&mut self) -> bool {
        self.editing.take().is_some()
    }

    pub fn available(&self, state: &Snapshot) -> bool {
        self.current.is_some() && jump::available(state)
    }

    fn save(&mut self, mark: Mark, label: Option<String>) {
        let Some(path) = &self.current else { return };
        if let Some(label) = label {
            self.files
                .entry(path.clone())
                .or_default()
                .insert(mark, label.trim().chars().take(120).collect());
        } else if let Some(marks) = self.files.get_mut(path) {
            marks.remove(&mark);
            if marks.is_empty() {
                self.files.remove(path);
            }
        }
        if self
            .editing
            .as_ref()
            .is_some_and(|(time, _, _)| *time == mark)
        {
            self.editing = None;
        }
        self.update_ticks();
        if let Some(writer) = &self.writer {
            writer.save(self.files.clone());
        }
    }

    pub fn nearby(&self, at: Duration, tolerance: f64) -> Option<String> {
        let marks = self.files.get(self.current.as_ref()?)?;
        let ms = at.as_millis() as u64;
        let distance = (tolerance * 1000.) as u64;
        let (&mark, label) = marks
            .range(
                Mark(ms.saturating_sub(distance), None)
                    ..=Mark(ms.saturating_add(distance), Some(u64::MAX)),
            )
            .min_by_key(|(key, _)| key.0.abs_diff(ms))?;
        Some(match (mark.1, label.is_empty()) {
            (Some(_), true) => format!("Loop {}", mark.stamp()),
            (Some(_), false) => format!("{label} · {}", mark.stamp()),
            (None, true) => format!("Bookmark {}", mark.stamp()),
            (None, false) => label.clone(),
        })
    }

    #[component]
    pub fn panel(&mut self, ui: &mut Ui<'_>, state: &Snapshot, width: f32) -> Option<Action> {
        let mut action = None;
        let mut change = None;
        sidebar::list_panel(width).gap(8.).show(ui, |ui| {
            row().width_full().align(Align::Center).show(ui, |ui| {
                text("Bookmarks").weight(600).grow(1.).show(ui);
                if button("Add")
                    .aria_label("Add bookmark")
                    .disabled(!self.available(state))
                    .show(ui)
                    .clicked()
                {
                    action = Some(Action::Bookmark(ui.now()));
                }
            });
            let Some(path) = &self.current else {
                text("Open a local file to save bookmarks.")
                    .color(Color::Muted)
                    .show(ui);
                return;
            };
            if let Some(mark) = Mark::active(state) {
                let saved = self.rows.binary_search(&mark).is_ok();
                if button(if saved { "Loop saved" } else { "Save loop" })
                    .width_full()
                    .disabled(saved || !self.available(state))
                    .show(ui)
                    .clicked()
                {
                    change = Some((mark, Some(String::new())));
                }
            }
            if let Some((mark, label, focus)) = &mut self.editing {
                text(mark.stamp()).color(Color::Muted).show(ui);
                let submit = text_input("Bookmark name", label)
                    .placeholder("Bookmark name")
                    .width_full()
                    .request_focus(std::mem::take(focus))
                    .show(ui)
                    .submitted();
                let mut cancel = false;
                row()
                    .gap(6.)
                    .width_full()
                    .justify(Justify::End)
                    .show(ui, |ui| {
                        cancel = button("Cancel").ghost().show(ui).clicked();
                        if button("Save").primary().show(ui).clicked() || submit {
                            change = Some((*mark, Some(label.clone())));
                        }
                    });
                if cancel {
                    ui.request_rebuild();
                    self.editing = None;
                }
            }
            let Some(marks) = self.files.get(path) else {
                text("Use Add to save a moment.")
                    .color(Color::Muted)
                    .show(ui);
                return;
            };
            each(0..self.rows.len())
                .item_height(58.)
                .standalone()
                .show(ui, |ui, i| {
                    let mark @ Mark(ms, end) = self.rows[i];
                    let position = Duration::from_millis(ms);
                    let stamp = mark.stamp();
                    let label = &marks[&mark];
                    row()
                        .key(mark)
                        .size_full()
                        .padding_x(sidebar::FOCUS_SPACE)
                        .gap(4.)
                        .align(Align::Center)
                        .show(ui, |ui| {
                            if button_base(stamp.as_str())
                                .ghost()
                                .width(0.)
                                .min_width(0.)
                                .grow(1.)
                                .height(50.)
                                .padding_x(6.)
                                .disabled(
                                    !jump::available(state)
                                        || state.duration.is_none_or(|d| {
                                            Duration::from_millis(end.unwrap_or(ms)) > d
                                        }),
                                )
                                .show_children(ui, |ui| {
                                    column().size_full().justify(Justify::Center).gap(2.).show(
                                        ui,
                                        |ui| {
                                            text(&stamp)
                                                .weight(600)
                                                .font_size(if end.is_some() { 12. } else { 14. })
                                                .ellipsis(true)
                                                .show(ui);
                                            if !label.is_empty() {
                                                text(label)
                                                    .ellipsis(true)
                                                    .font_size(12.)
                                                    .color(Color::Muted)
                                                    .show(ui);
                                            }
                                        },
                                    );
                                })
                                .clicked()
                            {
                                action = Some(match end {
                                    Some(b) => Action::Tool(VideoTool::LoopRange(
                                        position,
                                        Duration::from_millis(b),
                                    )),
                                    None => Action::Seek {
                                        position,
                                        now: ui.now(),
                                    },
                                });
                            }
                            if button("Edit").ghost().show(ui).clicked() {
                                self.editing = Some((mark, label.clone(), true));
                                ui.request_rebuild();
                            }
                            if controls::icon_button("Remove bookmark", &crate::icons::X)
                                .show(ui)
                                .clicked()
                            {
                                change = Some((mark, None));
                            }
                        });
                });
        });
        if let Some((mark, label)) = change {
            self.save(mark, label);
            ui.request_rebuild();
        }
        action
    }
}

impl PlayerView {
    pub(super) fn add_bookmark(&mut self, now: Duration) -> bool {
        let Some(player) = &self.playback else {
            return false;
        };
        let state = player.snapshot();
        if !self.bookmarks.available(&state) {
            return false;
        }
        let at = self.timeline_position(&state);
        let ms = at.as_millis() as u64;
        let message = if self.bookmarks.rows.binary_search(&Mark(ms, None)).is_ok() {
            "Already bookmarked"
        } else {
            self.bookmarks.save(Mark(ms, None), Some(String::new()));
            "Bookmarked"
        };
        self.notify(now, format!("{message} · {}", jump::timestamp(at)));
        true
    }
}

#[cfg(test)]
mod tests;
