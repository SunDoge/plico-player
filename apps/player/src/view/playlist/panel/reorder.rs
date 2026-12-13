use super::*;
use plico_tree::NodeId;

pub(super) const HEIGHT: f32 = 44.;

#[derive(Clone, Copy)]
struct DraggedRow(usize);

#[component]
pub(super) fn grip(ui: &mut Ui<'_>, index: usize) -> bool {
    let mut pressed = false;
    drag_source(DraggedRow(index))
        .size(20., 36.)
        .align(Align::Center)
        .justify(Justify::Center)
        .cursor(plico::CursorStyle::Grab)
        .show(ui, |ui| {
            pressed = ui.current_pressed();
            svg(&crate::icons::GRIP_VERTICAL)
                .size(16., 16.)
                .color(Color::Muted)
                .show(ui);
        });
    pressed
}

#[derive(Default)]
struct Reorder {
    viewport: Option<NodeId>,
    pressed: Option<usize>,
    tick: Option<Duration>,
    origin: Option<plico::drawing::Point>,
    first: Option<NodeId>,
    last: Option<NodeId>,
}

impl Reorder {
    fn scroll_delta(&mut self, ui: &mut Ui<'_>) -> f32 {
        let previous = self.tick.take();
        let (Some(id), Some(source)) = (self.viewport, self.pressed) else {
            return 0.;
        };
        let (Some(rect), Some(point)) = (ui.rect_of(id), ui.pointer_position()) else {
            return 0.;
        };
        if let Some(origin) = self.origin {
            if origin.distance(point) < 4. {
                return 0.;
            }
            self.origin = None;
        }
        if !matches!(drop_target_for::<DraggedRow>(ui, id).over, Some(DraggedRow(i)) if i == source)
        {
            return 0.;
        }
        let speed = plico::edge_scroll_speed(point.y as f32, rect.y0 as f32, rect.y1 as f32);
        let at_top = self
            .first
            .and_then(|id| ui.rect_of(id))
            .is_some_and(|r| r.y0 >= rect.y0 - 0.01);
        let at_bottom = self
            .last
            .and_then(|id| ui.rect_of(id))
            .is_some_and(|r| r.y1 <= rect.y1 + 0.01);
        if speed == 0. || (speed < 0. && at_top) || (speed > 0. && at_bottom) {
            return 0.;
        }
        let now = ui.now();
        self.tick = Some(now);
        ui.request_animation_frame();
        speed * (now.saturating_sub(previous.unwrap_or(now)).as_secs_f32() * 60.).min(3.)
    }
}

#[component]
pub(super) fn queue_rows(
    ui: &mut Ui<'_>,
    count: usize,
    reveal: Option<usize>,
    reorder: bool,
    mut render: impl FnMut(&mut Ui<'_>, usize) -> (NodeId, bool),
) -> Option<Action> {
    drag_drop_scope::<DraggedRow, _>(ui, |ui| {
        ui.local(Reorder::default, |state, ui| {
            let mut edit = None;
            let height = state
                .viewport
                .and_then(|id| ui.rect_of(id))
                .map_or(HEIGHT, |r| r.height() as f32);
            let prior = state.pressed;
            let options = VariableVirtualListOptions {
                reveal,
                scroll_by: if reorder { state.scroll_delta(ui) } else { 0. },
                // Keep pointer capture alive even after the source leaves overscan.
                keep_row: state.pressed.take(),
                ..Default::default()
            };
            state.first = None;
            state.last = None;
            let (viewport, _) = column()
                .width_full()
                .height(0.)
                .grow(1.)
                .clip(true)
                .show_id(ui, |ui| {
                    variable_virtual_list_with_options(
                        ui,
                        count,
                        HEIGHT,
                        height,
                        |i| i,
                        options,
                        |ui, index| {
                            let (id, pressed) = render(ui, index);
                            if pressed {
                                state.pressed = Some(index);
                            }
                            if index == 0 {
                                state.first = Some(id);
                            }
                            if index + 1 == count {
                                state.last = Some(id);
                            }
                            if reorder && let Some(action) = insertion(ui, id, index, count) {
                                edit = Some(action);
                            }
                        },
                    );
                });
            if state.pressed != prior {
                state.origin = ui.pointer_position();
                state.tick = None;
            }
            state.viewport = Some(viewport);
            ui.observe_layout(move |rect| {
                rect(viewport).is_some_and(|r| (r.height() as f32 - height).abs() > 0.01)
            });
            // Overscan rows are mounted even behind the search field.
            edit.filter(|_| {
                ui.rect_of(viewport)
                    .zip(ui.pointer_position())
                    .is_some_and(|(rect, point)| rect.contains(point))
            })
        })
    })
}

#[component]
fn insertion(ui: &mut Ui<'_>, id: NodeId, index: usize, count: usize) -> Option<Action> {
    let target = drop_target_for::<DraggedRow>(ui, id);
    let DraggedRow(from) = target.dropped.or(target.over)?;
    let below = ui.pointer_position()?.y >= ui.rect_of(id)?.center().y;
    let slot = index + usize::from(below);
    // Translate the insertion slot to an index after removing the source.
    let to = slot - usize::from(from < slot);
    if from == to || from >= count {
        return None;
    }
    if target.dropped.is_some() {
        return Some(Action::Edit(from, Edit::MoveTo(to)));
    }
    box_()
        .absolute(0., if below { HEIGHT - 2. } else { 0. })
        .width_full()
        .height(2.)
        .background(Color::Focus)
        .show(ui);
    None
}
