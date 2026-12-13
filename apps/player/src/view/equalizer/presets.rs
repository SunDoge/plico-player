use super::*;
use plico_platform::preferences::Preferences;

const KEY: &str = "equalizer-presets-v1";

#[derive(Clone, serde::Deserialize, serde::Serialize)]
struct Preset {
    name: String,
    preamp: i8,
    bands: [i8; 10],
}

impl Preset {
    fn curve(&self) -> Equalizer {
        Equalizer {
            enabled: true,
            preamp: self.preamp,
            bands: self.bands,
        }
    }
}

#[derive(Default)]
pub(in crate::view) struct Presets {
    store: Option<Preferences>,
    saved: Vec<Preset>,
    editing: Option<String>,
    deleting: Option<usize>,
    error: Option<&'static str>,
}

fn valid(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= 40
        && !name.chars().any(char::is_control)
        && !name.eq_ignore_ascii_case("Custom")
        && !PRESETS.iter().any(|p| p.0.eq_ignore_ascii_case(name))
}

impl Presets {
    pub(in crate::view) fn load(store: Preferences) -> Self {
        let mut library = Self {
            store: Some(store.clone()),
            ..Default::default()
        };
        for mut p in store.get::<Vec<Preset>>(KEY).unwrap_or_default() {
            p.name = p.name.trim().to_string();
            if valid(&p.name)
                && library.named(&p.name).is_none()
                && library.selected(p.curve()).is_none()
                && p.curve().validated() == p.curve()
            {
                library.saved.push(p);
            }
        }
        library
    }

    fn named(&self, name: &str) -> Option<usize> {
        self.saved
            .iter()
            .position(|p| p.name.eq_ignore_ascii_case(name))
    }

    fn selected(&self, eq: Equalizer) -> Option<usize> {
        PRESETS
            .iter()
            .position(|(_, db, gains)| (*db, *gains) == (eq.preamp, eq.bands))
            .or_else(|| {
                self.saved
                    .iter()
                    .position(|p| (p.preamp, p.bands) == (eq.preamp, eq.bands))
                    .map(|i| PRESETS.len() + i)
            })
    }

    fn close(&mut self) {
        self.editing = None;
        self.deleting = None;
        self.error = None;
    }

    fn commit(&mut self, next: Vec<Preset>) {
        if let Some(store) = &self.store
            && store.set(KEY, &next).is_err()
        {
            self.error = Some("Could not write equalizer presets.");
            return;
        }
        self.saved = next;
        self.close();
    }

    #[component]
    pub(super) fn show(&mut self, ui: &mut Ui<'_>, eq: &mut Equalizer, width: f32) {
        let mut selected = self.selected(*eq);
        let mut options: Vec<_> = PRESETS
            .iter()
            .map(|p| p.0)
            .chain(self.saved.iter().map(|p| p.name.as_str()))
            .enumerate()
            .map(|(i, name)| (Some(i), name))
            .collect();
        if selected.is_none() {
            options.push((None, "Custom"));
        }
        if choice(ui, "Equalizer preset", &mut selected, &options, width)
            && let Some(i) = selected
        {
            *eq = if let Some(&(_, preamp, bands)) = PRESETS.get(i) {
                Equalizer {
                    enabled: true,
                    preamp,
                    bands,
                }
            } else {
                self.saved[i - PRESETS.len()].curve()
            };
            self.close();
            ui.request_rebuild();
        }
        let saved = selected.and_then(|i| i.checked_sub(PRESETS.len()));
        if self.deleting != saved && self.deleting.is_some()
            || self.editing.is_some() && selected.is_some()
        {
            self.close();
        }
        if let Some(i) = self.deleting {
            text(format!("Delete “{}”?", self.saved[i].name))
                .wrap(true)
                .show(ui);
            row().gap(6.).show(ui, |ui| {
                if button("Delete").show(ui).clicked() {
                    let mut next = self.saved.clone();
                    next.remove(i);
                    self.commit(next);
                    ui.request_rebuild();
                }
                if button("Cancel").ghost().show(ui).clicked() {
                    self.close();
                    ui.request_rebuild();
                }
            });
        } else if let Some(name) = &mut self.editing {
            let submit = text_input("Preset name", name)
                .placeholder("Preset name")
                .width_full()
                .show(ui)
                .submitted();
            let name = name.trim().to_owned();
            let existing = self.named(&name);
            if !name.is_empty() && !valid(&name) {
                text("Use a non-reserved name of up to 40 characters.")
                    .wrap(true)
                    .color(Color::Danger)
                    .show(ui);
            }
            row().gap(6.).show(ui, |ui| {
                let save = button(if existing.is_some() {
                    "Replace"
                } else {
                    "Save"
                })
                .disabled(!valid(&name))
                .show(ui)
                .clicked();
                if save || (submit && existing.is_none() && valid(&name)) {
                    let mut next = self.saved.clone();
                    let p = Preset {
                        name,
                        preamp: eq.preamp,
                        bands: eq.bands,
                    };
                    if let Some(i) = existing {
                        next[i] = p;
                    } else {
                        next.push(p);
                    }
                    self.commit(next);
                    ui.request_rebuild();
                }
                if button("Cancel").ghost().show(ui).clicked() {
                    self.close();
                    ui.request_rebuild();
                }
            });
        } else if let Some(i) = saved {
            if button("Delete preset…").ghost().show(ui).clicked() {
                self.deleting = Some(i);
                ui.request_rebuild();
            }
        } else if button("Save preset…")
            .disabled(selected.is_some())
            .ghost()
            .show(ui)
            .clicked()
        {
            self.editing = Some(String::new());
            ui.request_rebuild();
        }
        if let Some(e) = self.error {
            text(e).color(Color::Danger).wrap(true).show(ui);
        }
    }
}

#[cfg(test)]
mod tests;
