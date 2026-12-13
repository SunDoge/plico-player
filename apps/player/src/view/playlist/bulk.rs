use super::*;

#[derive(Clone, Copy)]
pub(in crate::view) enum Bulk {
    Next,
    Top,
    Bottom,
    Keep,
    Remove,
}

impl PlayerView {
    pub(in crate::view) fn edit_selected(&mut self, op: Bulk) {
        let Some(mut selected) = self.list.selection.take() else {
            return;
        };
        let len = self.list.files.len();
        let current = self.list.current;
        if matches!(op, Bulk::Next) {
            selected.remove(&current);
        }
        if selected.is_empty() || selected.last().is_some_and(|&i| i >= len) {
            return;
        }
        self.series_scan = None;
        if matches!(op, Bulk::Next)
            && let Some(order) = &mut self.list.shuffle
        {
            order.queue_selected(&selected);
            self.list.durations.changed_order();
            return;
        }
        let mut order: Vec<_> = (0..len).filter(|i| !selected.contains(i)).collect();
        match op {
            Bulk::Keep => order = selected.into_iter().collect(),
            Bulk::Remove => {}
            Bulk::Top | Bulk::Bottom | Bulk::Next => {
                let at = match op {
                    Bulk::Top => 0,
                    Bulk::Bottom => order.len(),
                    _ => order.partition_point(|&i| i <= current),
                };
                order.splice(at..at, selected);
            }
        }
        // Removals preserve order. If the playing item disappears, prefer
        // its next surviving neighbour, falling back to the previous one.
        let successor = if matches!(op, Bulk::Remove | Bulk::Keep) {
            order.partition_point(|&i| i < current)
        } else {
            0
        };
        if self.list.reorder(order).is_none() {
            self.replace_removed(successor);
        }
    }
}

#[component]
pub(super) fn actions(ui: &mut Ui<'_>, count: usize, includes_current: bool) -> Option<Bulk> {
    let command = native_menu_button("Actions")
        .disabled(count == 0)
        .show(ui, || {
            vec![
                ContextMenuCommand::new("next", "Play next")
                    .enabled(count > usize::from(includes_current))
                    .into(),
                ContextMenuCommand::new("top", "Move to top").into(),
                ContextMenuCommand::new("bottom", "Move to bottom").into(),
                ContextMenuItem::Separator,
                ContextMenuCommand::new("keep", "Keep only selected").into(),
                ContextMenuCommand::new("remove", "Remove selected from playlist").into(),
            ]
        })?;
    match command.as_str() {
        "next" => Some(Bulk::Next),
        "top" => Some(Bulk::Top),
        "bottom" => Some(Bulk::Bottom),
        "keep" => Some(Bulk::Keep),
        "remove" => Some(Bulk::Remove),
        _ => None,
    }
}
