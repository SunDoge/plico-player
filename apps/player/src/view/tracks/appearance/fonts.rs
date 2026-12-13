use super::*;

#[derive(Default)]
struct State {
    open: bool,
    query: String,
    matches: Vec<Family>,
    cursor: usize,
}

fn name(family: Family) -> &'static str {
    family.name().unwrap_or("Default font")
}

#[component]
pub(super) fn font_picker(ui: &mut Ui<'_>, label: &str, font: &mut Family, width: f32) {
    ui.local(State::default, |state, ui| {
        let ready = Family::options().is_some();
        if !ready {
            ui.request_rebuild_at(ui.now() + Duration::from_millis(40));
        }
        let trigger = button(if ready {
            name(*font)
        } else {
            "Loading fonts…"
        })
        .width(width)
        .aria_label(label)
        .disabled(!ready);
        let was_open = state.open;
        let mut close = false;
        anchored_popover(label, &mut state.open)
            .trigger(trigger)
            .width(width)
            .dismiss_on_tab(true)
            .show(ui, |ui| {
                let initial = !was_open;
                if initial {
                    state.query.clear();
                }
                column().width_full().gap(6.).show(ui, |ui| {
                    let input = search_field("Search fonts", &mut state.query)
                        .placeholder("Search fonts")
                        .request_focus(initial)
                        .show(ui);
                    if !input.changed() && input.navigation() == Some(InputNavigation::Cancel) {
                        close = true;
                        return;
                    }
                    if initial || input.changed() {
                        let query = state.query.trim().to_lowercase();
                        state.matches.clear();
                        state.matches.extend(
                            std::iter::once(Family::default())
                                .chain(Family::options().into_iter().flatten())
                                .filter(|&family| {
                                    query.is_empty() || name(family).to_lowercase().contains(&query)
                                }),
                        );
                        state.cursor = if initial {
                            state.matches.iter().position(|f| f == font).unwrap_or(0)
                        } else {
                            0
                        };
                        ui.request_rebuild();
                    }
                    let count = state.matches.len();
                    if count == 0 {
                        text("No matching fonts").color(Color::Muted).show(ui);
                        return;
                    }
                    let (cursor, moved) = search::navigate(state.cursor, count, input.navigation());
                    state.cursor = cursor;
                    let reveal = (initial || input.changed() || moved).then_some(cursor);
                    virtual_list(
                        ui,
                        count,
                        34.,
                        34. * count.min(7) as f32,
                        reveal,
                        |ui, i| {
                            let family = state.matches[i];
                            let mut item = button(name(family))
                                .key(family.name())
                                .ghost()
                                .width_full()
                                .height(32.)
                                .tooltip(name(family));
                            if *font == family {
                                item = item.background(Color::ControlPressed);
                            }
                            if input.focused && i == cursor {
                                item = item.border(1., Color::Focus);
                            }
                            if item.show(ui).clicked() {
                                *font = family;
                                close = true;
                            }
                        },
                    );
                    if input.submitted() {
                        *font = state.matches[cursor];
                        close = true;
                    }
                });
            });
        if close {
            state.open = false;
            ui.request_rebuild();
        }
    });
}
