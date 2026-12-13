use super::*;

impl Playlist {
    #[component]
    fn edit_menu(
        ui: &mut Ui<'_>,
        index: usize,
        current: usize,
        count: usize,
        shuffle: Option<&Shuffle>,
    ) -> Option<Edit> {
        let command = native_menu_button("…")
            .tooltip("Playlist actions")
            .show(ui, || {
                vec![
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
                    ContextMenuCommand::new("keep", "Keep only this item")
                        .enabled(count > 1)
                        .into(),
                    ContextMenuCommand::new("remove", "Remove from playlist").into(),
                ]
            })?;
        match command.as_str() {
            "next" => Some(Edit::Next),
            "up" => Some(Edit::Up),
            "down" => Some(Edit::Down),
            "keep" => Some(Edit::Keep),
            "remove" => Some(Edit::Remove),
            _ => None,
        }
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
    pub(in crate::view) fn panel(&mut self, ui: &mut Ui<'_>, width: f32) -> Option<Action> {
        let mut action = None;
        sidebar::list_panel(width).gap(6.).show(ui, |ui| {
            let mut locate = false;
            row()
                .width_full()
                .gap(6.)
                .align(Align::Center)
                .show(ui, |ui| {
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
            if locate {
                self.filter.clear();
            }
            let input = search_field("Search playlist", &mut self.filter.query)
                .placeholder("Search playlist")
                .request_focus(std::mem::take(&mut self.focus_search))
                .show(ui);
            let changed = input.changed();
            if !changed && input.navigation() == Some(InputNavigation::Cancel) {
                action = Some(Action::Panel(Panel::Playlist));
            }
            if locate || changed {
                ui.request_rebuild();
            }
            let rows = self.filter.results(&self.files, changed);
            let count = rows.map_or(self.files.len(), <[usize]>::len);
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
                    action = Some(Action::Select(rows[selected]));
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
            virtual_list_fill(ui, count, 44., reveal, |ui, row_index| {
                let i = rows.map_or(row_index, |r| r[row_index]);
                let path = crate::media::display(&self.files[i]);
                let name = path
                    .file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy();
                row()
                    .key((i, self.files[i].as_os_str()))
                    .size_full()
                    .padding_x(sidebar::FOCUS_SPACE)
                    .gap(4.)
                    .align(Align::Center)
                    .show(ui, |ui| {
                        let item = button_base(name.as_ref())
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
                                fmt!("{}   {}", i + 1, name)
                                    .ellipsis(true)
                                    .grow(1.)
                                    .show(ui);
                            })
                            .clicked()
                        {
                            action = Some(Action::Select(i));
                        }
                        if let Some(edit) = Self::edit_menu(
                            ui,
                            i,
                            self.current,
                            self.files.len(),
                            self.shuffle.as_ref(),
                        ) {
                            action = Some(Action::Edit(i, edit));
                        }
                    });
            });
        });
        action
    }
}
