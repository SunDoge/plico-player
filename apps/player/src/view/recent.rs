use super::*;

#[component]
pub(super) fn panel(
    ui: &mut Ui<'_>,
    history: &crate::history::History,
    width: f32,
) -> Option<Action> {
    let mut action = None;
    let entries = history.entries();
    sidebar::list_panel(width).gap(6.).show(ui, |ui| {
        row().width_full().align(Align::Center).show(ui, |ui| {
            text("Recent").grow(1.).weight(600).show(ui);
            if button("Clear")
                .ghost()
                .disabled(entries.is_empty())
                .show(ui)
                .clicked()
            {
                action = Some(Action::ClearHistory);
            }
        });
        if button(if history.enabled() {
            "Disable and clear history"
        } else {
            "Enable history"
        })
        .ghost()
        .show(ui)
        .clicked()
        {
            action = Some(Action::ToggleHistory);
        }
        if entries.is_empty() {
            text("No recent files").color(Color::Muted).show(ui);
        } else {
            ui.local(String::new, |query, ui| {
                let input = search_field("Search recent files", query)
                    .placeholder("Search recent files")
                    .show(ui);
                let changed = input.changed();
                if changed {
                    ui.request_rebuild();
                } else if input.navigation() == Some(InputNavigation::Cancel) {
                    action = Some(Action::Panel(Panel::Recent));
                }
                let needle = query.to_lowercase();
                let rows: Vec<_> = entries
                    .iter()
                    .filter(|(path, _, _)| {
                        if needle.trim().is_empty() {
                            return true;
                        }
                        let path = path.to_string_lossy().to_lowercase();
                        needle.split_whitespace().all(|word| path.contains(word))
                    })
                    .collect();
                if rows.is_empty() {
                    text("No matching files").color(Color::Muted).show(ui);
                    return;
                }
                let (selected, moved) = search::cursor(ui, rows.len(), changed, input.navigation());
                if input.submitted() {
                    action = Some(Action::OpenRecent(rows[selected].0.clone()));
                }
                let reveal = (changed || moved).then_some(selected);
                each(0..rows.len())
                    .item_height(62.)
                    .standalone()
                    .reveal(reveal)
                    .show(ui, |ui, i| {
                        let (path, resume, duration) = rows[i];
                        if let Some(change) =
                            entry(ui, path, *resume, *duration, input.focused && selected == i)
                        {
                            action = Some(change);
                        }
                    });
            });
        }
    });
    action
}

#[component]
fn entry(
    ui: &mut Ui<'_>,
    path: &std::path::Path,
    resume: u64,
    duration: u64,
    selected: bool,
) -> Option<Action> {
    let mut action = None;
    let title = path.file_name().unwrap_or_default().to_string_lossy();
    let folder = path
        .parent()
        .and_then(|p| p.file_name())
        .unwrap_or_default()
        .to_string_lossy();
    row()
        .key(path)
        .size_full()
        .padding_x(sidebar::FOCUS_SPACE)
        .align(Align::Center)
        .show(ui, |ui| {
            let item = button_base(title.as_ref())
                .grow(1.)
                .width(0.)
                .min_width(0.)
                .height(54.)
                .padding_x(6.)
                .tooltip(path.to_string_lossy().into_owned());
            let item = if selected {
                item.background(Color::ControlHover)
                    .border(1., Color::Focus)
            } else {
                item.ghost()
            };
            if item
                .show_children(ui, |ui| {
                    column().width_full().gap(2.).show(ui, |ui| {
                        text(title.as_ref()).ellipsis(true).show(ui);
                        fmt!(
                            "{} / {}    {}",
                            clock_text(Duration::from_millis(resume)),
                            clock_text(Duration::from_millis(duration)),
                            folder
                        )
                        .ellipsis(true)
                        .color(Color::Muted)
                        .font_size(12.)
                        .show(ui);
                    });
                })
                .clicked()
            {
                action = Some(Action::OpenRecent(path.to_owned()));
            }
            if controls::icon_button(location::REVEAL, &crate::icons::FOLDER_OPEN)
                .show(ui)
                .clicked()
            {
                action = Some(Action::File(location::Operation::Reveal, path.to_owned()));
            }
            if controls::icon_button("Remove from recent files", &crate::icons::X)
                .show(ui)
                .clicked()
            {
                action = Some(Action::Forget(path.to_owned()));
            }
        });
    action
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::History;
    use plico_tree::{Size, TreeTester};

    #[derive(Default)]
    struct PanelTest(History, Option<Action>);

    impl TreeView for PanelTest {
        #[component]
        fn show(&mut self, ui: &mut Ui<'_>) {
            if let Some(action) = panel(ui, &self.0, 272.) {
                self.1 = Some(action);
            }
        }
    }

    #[test]
    fn recent_search_uses_full_paths_for_navigation_and_removal() {
        let mut view = PanelTest::default();
        view.0.toggle();
        let root = std::env::temp_dir();
        for name in ["A/Film.mkv", "StudioBravo/Film.mkv", "C/Trailer.mp4"] {
            view.0.remember(
                &root.join(name),
                Duration::from_secs(5),
                Duration::from_secs(20),
                false,
            );
        }
        let mut app = TreeTester::with_viewport(view, Size::new(272., 500.));
        app.frame();
        app.click("Search recent files");
        app.type_text("fiLM");
        assert!(!app.has_text("Trailer.mp4"));
        app.press_key("ArrowDown");
        app.press_key("Enter");
        assert!(
            matches!(&app.view().1, Some(Action::OpenRecent(path)) if path == &root.join("A/Film.mkv"))
        );
        app.click("Clear search");
        app.type_text("mkv StudioBravo");
        app.click(location::REVEAL);
        assert!(
            matches!(&app.view().1, Some(Action::File(location::Operation::Reveal, path)) if path == &root.join("StudioBravo/Film.mkv"))
        );
        app.click("Remove from recent files");
        assert!(
            matches!(&app.view().1, Some(Action::Forget(path)) if path == &root.join("StudioBravo/Film.mkv"))
        );
    }
}
