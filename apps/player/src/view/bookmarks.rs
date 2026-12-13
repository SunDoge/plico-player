//! User-created local bookmarks are independent of automatic resume history.
use super::*;
use crate::preferences::Writer;
use plico_platform::preferences::Preferences;
use std::{collections::BTreeMap, path::Path, sync::Arc};

const KEY: &str = "bookmarks-v1";
type Library = BTreeMap<PathBuf, BTreeMap<u64, String>>;

#[derive(Default)]
pub(super) struct Bookmarks {
    files: Library,
    writer: Option<Writer<Library>>,
    current: Option<PathBuf>,
    pub ticks: Arc<[u64]>,
    editing: Option<(u64, String, bool)>,
}

impl Bookmarks {
    pub fn from_store(store: Preferences) -> Self {
        Self {
            files: store.get(KEY).unwrap_or_default(),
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

    fn update_ticks(&mut self) {
        self.ticks = self
            .current
            .as_ref()
            .and_then(|p| self.files.get(p))
            .map(|marks| marks.keys().copied().collect())
            .unwrap_or_default();
    }

    pub fn cancel_edit(&mut self) -> bool {
        self.editing.take().is_some()
    }

    pub fn available(&self, state: &Snapshot) -> bool {
        self.current.is_some() && jump::available(state)
    }

    fn save(&mut self, ms: u64, label: Option<String>) {
        let Some(path) = &self.current else { return };
        if let Some(label) = label {
            self.files
                .entry(path.clone())
                .or_default()
                .insert(ms, label.trim().chars().take(120).collect());
        } else if let Some(marks) = self.files.get_mut(path) {
            marks.remove(&ms);
            if marks.is_empty() {
                self.files.remove(path);
            }
        }
        if self
            .editing
            .as_ref()
            .is_some_and(|(time, _, _)| *time == ms)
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
        let (&time, label) = marks
            .range(ms.saturating_sub(distance)..=ms.saturating_add(distance))
            .min_by_key(|(t, _)| t.abs_diff(ms))?;
        Some(if label.is_empty() {
            format!("Bookmark {}", jump::timestamp(Duration::from_millis(time)))
        } else {
            label.clone()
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
            if let Some((ms, label, focus)) = &mut self.editing {
                text(jump::timestamp(Duration::from_millis(*ms)))
                    .color(Color::Muted)
                    .show(ui);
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
                            change = Some((*ms, Some(label.clone())));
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
            virtual_list_fill(ui, self.ticks.len(), 58., None, |ui, i| {
                let ms = self.ticks[i];
                let position = Duration::from_millis(ms);
                let stamp = jump::timestamp(position);
                let label = &marks[&ms];
                row()
                    .key(ms)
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
                                !state.seekable || state.duration.is_none_or(|d| position > d),
                            )
                            .show_children(ui, |ui| {
                                column().size_full().justify(Justify::Center).gap(2.).show(
                                    ui,
                                    |ui| {
                                        text(&stamp).weight(600).show(ui);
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
                            action = Some(Action::Seek {
                                position,
                                now: ui.now(),
                            });
                        }
                        if button("Edit").ghost().show(ui).clicked() {
                            self.editing = Some((ms, label.clone(), true));
                            ui.request_rebuild();
                        }
                        if controls::icon_button("Remove bookmark", &crate::icons::X)
                            .show(ui)
                            .clicked()
                        {
                            change = Some((ms, None));
                        }
                    });
            });
        });
        if let Some((ms, label)) = change {
            self.save(ms, label);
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
        let message = if self.bookmarks.ticks.binary_search(&ms).is_ok() {
            "Already bookmarked"
        } else {
            self.bookmarks.save(ms, Some(String::new()));
            "Bookmarked"
        };
        self.notify(now, format!("{message} · {}", jump::timestamp(at)));
        true
    }
}

#[cfg(test)]
mod tests;
