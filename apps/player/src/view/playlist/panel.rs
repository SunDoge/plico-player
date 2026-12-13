use super::*;
mod reorder;

#[derive(Clone, Copy)]
struct SavedPoint {
    at: Duration,
    automatic: bool,
}

impl SavedPoint {
    fn alternative(self, index: usize) -> Action {
        Action::SelectAt(
            index,
            if self.automatic {
                Duration::ZERO
            } else {
                self.at
            },
        )
    }
}

impl Playlist {
    #[component]
    fn edit_menu(
        ui: &mut Ui<'_>,
        index: usize,
        current: usize,
        count: usize,
        shuffle: Option<&Shuffle>,
        path: &std::path::Path,
        saved: Option<SavedPoint>,
    ) -> Option<Action> {
        let local = !crate::media::is_url(path);
        let command = native_menu_button("…")
            .tooltip("Playlist actions")
            .show(ui, || {
                let mut menu = vec![
                    ContextMenuCommand::new("next", "Play next")
                        .enabled(
                            index != current
                                && shuffle.map_or(index != current + 1, |order| {
                                    order.next() != Some(index)
                                }),
                        )
                        .into(),
                    ContextMenuCommand::new("up", "Move up")
                        .enabled(index > 0)
                        .into(),
                    ContextMenuCommand::new("down", "Move down")
                        .enabled(index + 1 < count)
                        .into(),
                    ContextMenuItem::Separator,
                    ContextMenuCommand::new("reveal", location::REVEAL)
                        .enabled(local)
                        .into(),
                    ContextMenuCommand::new("copy", location::COPY)
                        .enabled(local)
                        .into(),
                    ContextMenuItem::Separator,
                    ContextMenuCommand::new("keep", "Keep only this item")
                        .enabled(count > 1)
                        .into(),
                    ContextMenuCommand::new("remove", "Remove from playlist").into(),
                ];
                if let Some(saved) = saved {
                    let label = if saved.automatic {
                        "Play from beginning".to_owned()
                    } else {
                        format!("Resume at {}", clock_text(saved.at))
                    };
                    menu.insert(0, ContextMenuCommand::new("alternate-start", label).into());
                }
                menu
            })?;
        let edit = match command.as_str() {
            "reveal" if local => {
                return Some(Action::File(location::Operation::Reveal, path.to_owned()));
            }
            "copy" if local => {
                return Some(Action::File(location::Operation::Copy, path.to_owned()));
            }
            "alternate-start" => return Some(saved?.alternative(index)),
            "next" => Edit::Next,
            "up" => Edit::Up,
            "down" => Edit::Down,
            "keep" => Edit::Keep,
            "remove" => Edit::Remove,
            _ => return None,
        };
        Some(Action::Edit(index, edit))
    }

    #[component]
    fn arrange_menu(ui: &mut Ui<'_>, enabled: bool) -> Option<Arrange> {
        let command = native_menu_button("Sort")
            .tooltip("Organize entire playlist")
            .disabled(!enabled)
            .show(ui, || {
                vec![
                    ContextMenuCommand::new("name", "Sort playlist by name").into(),
                    ContextMenuCommand::new("path", "Sort playlist by path").into(),
                    ContextMenuCommand::new("reverse", "Reverse playlist").into(),
                    ContextMenuItem::Separator,
                    ContextMenuCommand::new("dedup", "Remove duplicate entries").into(),
                ]
            })?;
        match command.as_str() {
            "name" => Some(Arrange::Name),
            "path" => Some(Arrange::Path),
            "reverse" => Some(Arrange::Reverse),
            "dedup" => Some(Arrange::Deduplicate),
            _ => None,
        }
    }

    #[component]
    pub(in crate::view) fn panel(
        &mut self,
        ui: &mut Ui<'_>,
        width: f32,
        position: Duration,
        history: &crate::history::History,
        automatic: bool,
    ) -> Option<Action> {
        let mut action = None;
        native_drop_target(&[DropFormat::UriList], &[])
            .width(width)
            .height_full()
            .padding(sidebar::FOCUS_SPACE)
            .gap(6.)
            .show(ui, |ui, drop| {
                let files = dropped_files(&drop.dropped);
                if !files.is_empty() {
                    action = Some(Action::Append(files));
                }
                let mut locate = false;
                row()
                    .width_full()
                    .height(36.)
                    .gap(6.)
                    .align(Align::Center)
                    .show(ui, |ui| {
                        if drop.over.is_some() {
                            row()
                                .width_full()
                                .height_full()
                                .radius(8.)
                                .background(Color::ControlHover)
                                .align(Align::Center)
                                .justify(Justify::Center)
                                .show(ui, |ui| {
                                    text("Drop to add to playlist").weight(600).show(ui);
                                });
                            return;
                        }
                        locate = button_base("Show current item")
                            .tooltip(format!(
                                "Show current item · {} / {}",
                                self.current + 1,
                                self.files.len()
                            ))
                            .ghost()
                            .grow(1.)
                            .min_width(0.)
                            .height(32.)
                            .radius(8.)
                            .padding_x(4.)
                            .align(Align::Center)
                            .show_children(ui, |ui| {
                                fmt!("{} / {}", self.current + 1, self.files.len())
                                    .font_size(13.)
                                    .ellipsis(true)
                                    .grow(1.)
                                    .show(ui);
                            })
                            .clicked();
                        let mut shuffle = self.shuffle.is_some();
                        if checkbox("Shuffle", &mut shuffle)
                            .disabled(self.files.len() < 2)
                            .show(ui)
                            .changed()
                        {
                            action = Some(Action::Shuffle);
                        }
                        if button(self.repeat.label()).ghost().show(ui).clicked() {
                            action = Some(Action::Repeat);
                        }
                    });

                if let Some(selected) = &mut self.selection {
                    let matches = self.filter.results(&self.files, &self.web, false);
                    let total = matches.map_or(self.files.len(), <[usize]>::len);
                    row().width_full().gap(4.).show(ui, |ui| {
                        let all = total != 0 && selected.len() == total;
                        if button(if all { "None" } else { "All" })
                            .disabled(total == 0)
                            .padding_x(8.)
                            .show(ui)
                            .clicked()
                        {
                            if all {
                                selected.clear();
                            } else if let Some(rows) = matches {
                                selected.extend(rows.iter().copied());
                            } else {
                                selected.extend(0..total);
                            }
                            ui.request_rebuild();
                        }
                        if let Some(op) =
                            bulk::actions(ui, selected.len(), selected.contains(&self.current))
                        {
                            action = Some(Action::Bulk(op));
                        }
                        row().grow(1.).show(ui, |_| {});
                    });
                } else {
                    row().width_full().gap(4.).show(ui, |ui| {
                        if button("Add…").padding_x(7.).show(ui).clicked() {
                            action = Some(Action::Choose(Picker::Append));
                        }
                        if button("Folder…")
                            .padding_x(6.)
                            .tooltip("Add folder")
                            .ghost()
                            .show(ui)
                            .clicked()
                        {
                            action = Some(Action::Choose(Picker::AppendFolder));
                        }
                        if button("Save…")
                            .padding_x(6.)
                            .tooltip("Save list")
                            .ghost()
                            .show(ui)
                            .clicked()
                        {
                            action = Some(Action::Choose(Picker::SaveList));
                        }
                        row().grow(1.).show(ui, |_| {});
                        if let Some(order) = Self::arrange_menu(ui, self.files.len() > 1) {
                            action = Some(Action::Arrange(order));
                        }
                    });
                }
                if self.files.len() > 1 {
                    let selecting = self.selection.is_some();
                    row()
                        .width_full()
                        .gap(4.)
                        .align(Align::Center)
                        .show(ui, |ui| {
                            let summary = if let Some(items) = &self.selection {
                                format!("{} selected", items.len())
                            } else {
                                self.durations.summary(
                                    &self.files,
                                    self.current,
                                    self.shuffle.as_ref(),
                                    position,
                                    automatic.then_some(history),
                                )
                            };
                            text(summary)
                                .grow(1.)
                                .font_size(12.)
                                .color(Color::Muted)
                                .ellipsis(true)
                                .show(ui);
                            if button(if selecting { "Done" } else { "Select" })
                                .ghost()
                                .padding_x(6.)
                                .height(26.)
                                .show(ui)
                                .clicked()
                            {
                                self.selection = (!selecting).then(Default::default);
                                ui.request_rebuild();
                            }
                        });
                }
                if locate {
                    self.filter.clear();
                }
                let input = search_field("Search playlist", &mut self.filter.query)
                    .placeholder("Search playlist")
                    .request_focus(std::mem::take(&mut self.focus_search))
                    .show(ui);
                let changed = input.changed();
                if !changed && input.navigation() == Some(InputNavigation::Cancel) {
                    if self.selection.take().is_none() {
                        action = Some(Action::Panel(Panel::Playlist));
                    } else {
                        ui.request_rebuild();
                    }
                }
                if locate || changed {
                    if let Some(items) = &mut self.selection {
                        items.clear();
                    }
                    ui.request_rebuild();
                }
                let rows = self.filter.results(&self.files, &self.web, changed);
                let count = rows.map_or(self.files.len(), <[usize]>::len);
                let mut activate = None;
                let mut cursor = None;
                let mut navigating = false;
                if let Some(rows) = rows {
                    if rows.is_empty() {
                        text("No matching items").color(Color::Muted).show(ui);
                        return;
                    }
                    let (selected, moved) =
                        super::super::search::cursor(ui, rows.len(), changed, input.navigation());
                    navigating = moved;
                    cursor = input.focused.then_some(selected);
                    if input.submitted() {
                        activate = Some(rows[selected]);
                    }
                    fmt!("{} of {} items", rows.len(), self.files.len())
                        .font_size(12.)
                        .color(Color::Muted)
                        .show(ui);
                }
                // A reveal cancels wheel momentum. Issue it once per selection,
                // not on every video frame while the user browses the list.
                let reveal = ui.local(
                    || None,
                    |previous, _| {
                        let selected = (self.current, self.files.len());
                        let moved = previous.replace(selected) != Some(selected);
                        if navigating || (changed && rows.is_some()) {
                            cursor.or(Some(0))
                        } else if moved || locate || changed {
                            rows.map_or(Some(self.current), |r| r.binary_search(&self.current).ok())
                        } else {
                            None
                        }
                    },
                );
                let reorder = self.selection.is_none() && rows.is_none() && count > 1;
                let moved = reorder::queue_rows(ui, count, reveal, reorder, |ui, row_index| {
                    let i = rows.map_or(row_index, |r| r[row_index]);
                    let path = crate::media::display(&self.files[i]);
                    let name = path
                        .file_name()
                        .unwrap_or(path.as_os_str())
                        .to_string_lossy();
                    let name = self
                        .web
                        .get(&i)
                        .and_then(|entry| entry.title.as_deref())
                        .unwrap_or(name.as_ref());
                    // Only query visible rows. Duplicates of the playing file
                    // share its live position, not the last disk checkpoint.
                    let saved = if path.is_absolute()
                        && self.files.get(self.current) != Some(&self.files[i])
                    {
                        let at = history.resume_point(path);
                        let length = self.durations.values.get(&i).copied().flatten();
                        (!at.is_zero() && length.is_none_or(|d| at < d))
                            .then_some(SavedPoint { at, automatic })
                    } else {
                        None
                    };
                    let mut pressed = false;
                    let (id, _) = row()
                        .key((i, self.files[i].as_os_str()))
                        .width_full()
                        .height(reorder::HEIGHT)
                        .padding_x(sidebar::FOCUS_SPACE)
                        .gap(4.)
                        .align(Align::Center)
                        .show_id(ui, |ui| {
                            if reorder {
                                pressed = reorder::grip(ui, i);
                            }
                            if let Some(items) = &self.selection {
                                let mut checked = items.contains(&i);
                                if checkbox(format!("Select item {}", i + 1), &mut checked)
                                    .indicator_only()
                                    .show(ui)
                                    .changed()
                                {
                                    activate = Some(i);
                                }
                            }
                            let item = button_base(name)
                                .width(0.)
                                .min_width(0.)
                                .grow(1.)
                                .height(36.)
                                .radius(8.)
                                .padding_x(8.)
                                .align(Align::Center)
                                .tooltip(path.to_string_lossy().into_owned());
                            let item = if i == self.current {
                                item.primary()
                            } else if cursor == Some(row_index) {
                                item.background(Color::ControlHover)
                                    .border(1., Color::Focus)
                            } else {
                                item.ghost()
                            };
                            if item
                                .show_children(ui, |ui| {
                                    // Give the clock its intrinsic width before ellipsizing the title.
                                    column()
                                        .width(0.)
                                        .min_width(0.)
                                        .grow(1.)
                                        .padding_right(6.)
                                        .show(ui, |ui| {
                                            fmt!("{}   {}", i + 1, name).ellipsis(true).show(ui);
                                            if let Some(saved) = saved {
                                                let label = if saved.automatic {
                                                    "Resume"
                                                } else {
                                                    "Saved"
                                                };
                                                fmt!("{label} · {}", clock_text(saved.at))
                                                    .font_size(11.)
                                                    .color(Color::Muted)
                                                    .ellipsis(true)
                                                    .show(ui);
                                            }
                                        });
                                    if let Some(Some(duration)) = self.durations.values.get(&i) {
                                        text(clock_text(*duration)).font_size(12.).show(ui);
                                    }
                                })
                                .clicked()
                            {
                                activate = Some(i);
                            }
                            if self.selection.is_none()
                                && let Some(change) = Self::edit_menu(
                                    ui,
                                    i,
                                    self.current,
                                    self.files.len(),
                                    self.shuffle.as_ref(),
                                    &self.files[i],
                                    saved,
                                )
                            {
                                action = Some(change);
                            }
                        });
                    (id, pressed)
                });
                if let Some(i) = activate {
                    if let Some(selected) = &mut self.selection {
                        if !selected.insert(i) {
                            selected.remove(&i);
                        }
                        ui.request_rebuild();
                    } else {
                        action = Some(Action::Select(i));
                    }
                }
                if moved.is_some() {
                    action = moved;
                }
            });
        action
    }
}

#[test]
fn saved_position_follows_the_row_and_menu_overrides_the_preference() {
    use plico_renderer::FrameSource;
    use plico_tree::{Size, TreeTester};
    #[derive(Default)]
    struct Harness {
        list: Playlist,
        history: crate::history::History,
        automatic: bool,
        picked: Option<Action>,
    }
    impl TreeView for Harness {
        #[component]
        fn show(&mut self, ui: &mut Ui<'_>) {
            if let Some(action) =
                self.list
                    .panel(ui, 272., Duration::ZERO, &self.history, self.automatic)
            {
                self.picked = Some(action);
            }
        }
    }
    let at = Duration::from_millis(65250);
    for automatic in [false, true] {
        let file = std::env::temp_dir().join("Episode 01.mp4");
        let mut view = Harness {
            automatic,
            ..Default::default()
        };
        view.history.toggle();
        view.history
            .remember(&file, at, Duration::from_secs(300), false);
        view.list.replace(vec![
            file.clone(),
            std::env::temp_dir().join("Episode 02.mp4"),
        ]);
        view.list.choose(1);
        let mut app = TreeTester::with_viewport(view, Size::new(272., 510.));
        app.frame();
        let label = if automatic {
            "Resume · 1:05"
        } else {
            "Saved · 1:05"
        };
        let detail = app.text_bounds(label).unwrap();
        let [_, y, _, height] = app.find("Episode 01.mp4").unwrap().bounds.map(f64::from);
        assert!(
            detail.y0 >= y && detail.y1 <= y + height,
            "{detail:?} vs {y} + {height}"
        );
        app.click("…");
        let request = app.source.take_effect().unwrap();
        let EffectPayload::ContextMenuShow(menu) = &request.payload else {
            panic!("expected playlist menu")
        };
        let ContextMenuItem::Command(command) = &menu.items[0] else {
            panic!("expected command")
        };
        assert_eq!(
            command.label,
            if automatic {
                "Play from beginning"
            } else {
                "Resume at 1:05"
            }
        );
        app.source.complete_effect(EffectCompletion {
            id: request.id,
            op: request.payload.op(),
            result: EffectResult::ContextMenuSelection(Some(command.id.clone())),
        });
        let expected = if automatic { Duration::ZERO } else { at };
        assert!(
            matches!(app.view().picked, Some(Action::SelectAt(0, position)) if position == expected)
        );
        app.view_mut().history.forget(&file, None);
        app.source.request_rebuild();
        app.frame();
        assert!(!app.has_text(label));
    }
}
