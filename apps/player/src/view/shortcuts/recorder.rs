//! A focused widget receives keys inside the modal, before application shortcuts.
use super::*;
use plico_renderer::{Scene, UiEvent};
use plico_tree::{
    BoxConstraints, DirtyFlags, EventCx, EventResult, LayoutCx, PaintCx, Size, Widget, WidgetSpec,
};

pub(super) struct Recorder;
pub(super) struct CaptureKey(Option<KeyEvent>);

impl WidgetSpec for Recorder {
    type Widget = CaptureKey;
    type Response = Option<KeyEvent>;
    fn mount(self) -> (CaptureKey, Self::Response) {
        (CaptureKey(None), None)
    }
    fn update(self, input: &mut CaptureKey) -> (DirtyFlags, Self::Response) {
        (DirtyFlags::empty(), input.0.take())
    }
}
impl Widget for CaptureKey {
    plico_tree::impl_widget_any!();
    fn focusable(&self) -> bool {
        true
    }
    fn layout(&mut self, _: &mut LayoutCx<'_>, bounds: BoxConstraints) -> Size {
        bounds.min
    }
    fn paint(&self, _: &mut PaintCx<'_>, _: &mut Scene) {}
    fn on_event(&mut self, _: &mut EventCx<'_>, event: &UiEvent) -> EventResult {
        let UiEvent::Key(key) = event else {
            return EventResult::IGNORED;
        };
        if key.phase != plico::KeyPhase::Down
            || key.repeat
            || key.synthetic
            || matches!(
                key.key.as_str(),
                "Control" | "Shift" | "Alt" | "Meta" | "Super" | "AltGraph"
            )
        {
            return EventResult::HANDLED;
        }
        self.0 = Some(key.clone());
        EventResult {
            consume_key_text: true,
            ..EventResult::REBUILD
        }
    }
}
