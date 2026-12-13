use super::*;

pub(in crate::view) struct Editor {
    binding: Option<&'static Binding>,
    draft: Option<Keymap>,
    focus: bool,
    pub(in crate::view) error: Option<String>,
}

impl Editor {
    fn propose(&mut self, map: &Keymap, command: Command, event: Option<&KeyEvent>) {
        match map.change(command, event) {
            Ok(next) => {
                self.error = None;
                self.draft = Some(next);
            }
            Err(error) => {
                self.error = Some(error);
                self.draft = None;
            }
        }
    }

    #[component]
    fn show(&mut self, ui: &mut Ui<'_>, map: &Keymap) -> (bool, Option<Keymap>) {
        let Some(binding) = self.binding else {
            text("Reset all shortcuts?")
                .font_size(18.)
                .weight(600)
                .show(ui);
            text("Your custom keys will be replaced by the defaults.")
                .wrap(true)
                .show(ui);
            if let Some(error) = &self.error {
                text(error).color(Color::Danger).wrap(true).show(ui);
            }
            return row()
                .width_full()
                .gap(8.)
                .justify(Justify::End)
                .show(ui, |ui| {
                    let cancel = button("Cancel").ghost().show(ui).clicked();
                    let reset = button("Reset shortcuts").primary().show(ui).clicked();
                    (cancel, reset.then(Keymap::default))
                })
                .inner;
        };
        let (id, event) = ui.widget(recorder::Recorder);
        if let Some(event) = event {
            self.propose(map, binding.1, Some(&event));
        }
        text(binding.0).font_size(18.).weight(600).show(ui);
        text("Press a key or combination")
            .color(Color::Muted)
            .show(ui);
        let shown = self.draft.as_ref().unwrap_or(map);
        let label = labels(shown, binding);
        let reply = button(label.as_str())
            .aria_label(format!("Record shortcut: {label}"))
            .width_full()
            .show(ui);
        if reply.clicked() || std::mem::take(&mut self.focus) {
            ui.request_focus(id);
        }
        column().width_full().height(34.).show(ui, |ui| {
            if let Some(error) = &self.error {
                text(error)
                    .color(Color::Danger)
                    .font_size(13.)
                    .wrap(true)
                    .show(ui);
            } else {
                text("Save replaces all keys for this action.")
                    .color(Color::Muted)
                    .font_size(13.)
                    .wrap(true)
                    .show(ui);
            }
        });
        let mut cancel = false;
        let mut save = None;
        row()
            .width_full()
            .gap(6.)
            .align(Align::Center)
            .show(ui, |ui| {
                if button("Default").ghost().show(ui).clicked() {
                    self.propose(map, binding.1, None);
                    ui.request_focus(id);
                    ui.request_rebuild();
                }
                column().grow(1.).show(ui, |_| {});
                cancel = button("Cancel").ghost().show(ui).clicked();
                if button("Save")
                    .primary()
                    .disabled(self.draft.is_none())
                    .show(ui)
                    .clicked()
                {
                    save = self.draft.clone();
                }
            });
        (cancel, save)
    }
}

fn labels(map: &Keymap, binding: &'static Binding) -> String {
    let mut labels = Vec::new();
    for shortcut in map.keys(binding) {
        let label = shortcut.label();
        if !labels.contains(&label) {
            labels.push(label);
        }
        if labels.len() == 2 {
            break;
        }
    }
    if labels.is_empty() {
        "Unassigned".into()
    } else {
        labels.join(" / ")
    }
}

// Mounted only while browsing. Returning from the editor remounts the
// list with fresh labels, without reformatting every video frame.
struct Entry {
    group: &'static str,
    binding: &'static Binding,
    label: String,
    keywords: String,
    action: String,
}

fn entries(map: &Keymap) -> Vec<Entry> {
    let mut entries = Vec::new();
    for &(group, rows) in GROUPS {
        for binding in rows {
            let title = binding.0;
            let label = labels(map, binding);
            entries.push(Entry {
                group,
                binding,
                keywords: format!("{group} {title} {label}").to_lowercase(),
                label,
                action: format!("Change {title}"),
            });
        }
    }
    entries
}

#[component]
fn list(ui: &mut Ui<'_>, rows: &[Entry], filter: &str, width: f32) -> Option<Editor> {
    let mut edit = None;
    let mut previous = None;
    for entry in rows {
        if !filter
            .split_whitespace()
            .all(|word| entry.keywords.contains(word))
        {
            continue;
        }
        if previous != Some(entry.group) {
            text(entry.group)
                .key(entry.group)
                .color(Color::Muted)
                .weight(600)
                .font_size(13.)
                .show(ui);
            previous = Some(entry.group);
        }
        let title = entry.binding.0;
        row()
            .key(title)
            .width(width)
            .align(Align::Center)
            .gap(6.)
            .show(ui, |ui| {
                text(title).font_size(13.).grow(1.).wrap(true).show(ui);
                if button(entry.label.as_str())
                    .aria_label(entry.action.as_str())
                    .disabled(!entry.binding.editable())
                    .height(26.)
                    .padding_x(8.)
                    .padding_y(2.)
                    .show(ui)
                    .clicked()
                {
                    edit = Some(Editor {
                        binding: Some(entry.binding),
                        draft: None,
                        focus: true,
                        error: None,
                    });
                }
            });
    }
    if previous.is_none() {
        text("No matching shortcuts").color(Color::Muted).show(ui);
    }
    edit
}

impl PlayerView {
    #[component]
    pub(in crate::view) fn shortcuts_dialog(&mut self, ui: &mut Ui<'_>) {
        let [width, height] = ui.viewport_size();
        let width = (width - 32.).clamp(300., 540.);
        let mut done = false;
        let mut cancel = false;
        let response = modal("Keyboard shortcuts", self.shortcut_search.is_some())
            .width(width)
            .show(ui, |ui| {
                let Some(query) = &mut self.shortcut_search else {
                    return;
                };
                if let Some(editor) = &mut self.key_editor {
                    let (back, save) = editor.show(ui, &self.keymap);
                    cancel = back;
                    if let Some(next) = save {
                        self.pending = Some(Action::UpdateKeys(next));
                    }
                    return;
                }
                row().width_full().align(Align::Center).show(ui, |ui| {
                    text("Keyboard shortcuts")
                        .weight(600)
                        .font_size(18.)
                        .grow(1.)
                        .show(ui);
                    if self.keymap.customized()
                        && button("Reset all").ghost().padding_x(6.).show(ui).clicked()
                    {
                        self.key_editor = Some(Editor {
                            binding: None,
                            focus: false,
                            draft: None,
                            error: None,
                        });
                        ui.request_rebuild();
                    }
                    done = button("Done").ghost().show(ui).clicked();
                });
                text_input("Find shortcut", query)
                    .autofocus(true)
                    .width_full()
                    .placeholder("Search actions or keys")
                    .show(ui);
                let filter = query.trim().to_lowercase();
                ui.local(
                    || entries(&self.keymap),
                    |rows, ui| {
                        sidebar::scroller()
                            .key(&filter)
                            .width_full()
                            .height((height - 180.).clamp(80., 430.))
                            .show(ui, |ui| {
                                column().width(width - 56.).gap(5.).show(ui, |ui| {
                                    if let Some(edit) = list(ui, rows, &filter, width - 56.) {
                                        self.key_editor = Some(edit);
                                        ui.request_rebuild();
                                    }
                                });
                            });
                    },
                );
            });
        if cancel || response.dismissed() || done {
            if self.key_editor.take().is_none() {
                self.shortcut_search = None;
            }
            ui.request_rebuild();
        }
    }
}
