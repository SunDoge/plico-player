//! Keep Slider's keyboard, touch and accessibility behavior. Hover needs
//! declaration updates even when playback (and therefore the UI) is asleep.
use crate::ffmpeg::Tracks;
use plico::drawing::{Affine, Rect};
use plico_renderer::{
    Modifiers, PointerButton, PointerPhase, PointerType, Scene, SemanticNode, UiEvent,
};
use plico_tree::{
    AccessCx, BoxConstraints, CursorStyle, DirtyFlags, EventCx, EventResult, LayoutCx, PaintCx,
    Response, Size, Widget, WidgetSpec,
    widgets::{Slider, SliderWidget},
};
use std::sync::Arc;

pub(super) struct Track<'a>(pub Slider<'a>, pub Arc<Tracks>, pub f64, pub Arc<[u64]>);
pub(super) struct Retained {
    slider: SliderWidget,
    tracks: Arc<Tracks>,
    duration: f64,
    bookmarks: Arc<[u64]>,
    drag: Option<Drag>,
    cancelled: bool,
}

struct Drag {
    pointer: f64,
    target: f64,
    fine: bool,
}

impl Drag {
    // Integrate pointer deltas so pressing or releasing Shift never snaps the
    // playhead back to the cursor. Cap fine motion at 10 ms per logical pixel.
    fn advance(&mut self, x: f64, fine: bool, rect: Rect, duration: f64) -> f64 {
        let length = (rect.width() - 2. * super::INSET).max(1.);
        let start = rect.x0 + super::INSET;
        let scale = if fine {
            (0.01 * length / duration).min(0.1)
        } else {
            1.
        };
        self.target = (self.target + (x - self.pointer) * scale).clamp(start, start + length);
        self.pointer = x;
        self.fine = fine;
        self.target
    }
}

#[derive(Default)]
pub(super) struct Interaction {
    pub fine: bool,
    pub cancelled: bool,
}

impl WidgetSpec for Track<'_> {
    type Widget = Retained;
    type Response = (Response, Interaction);

    fn mount(self) -> (Retained, Self::Response) {
        let (widget, response) = self.0.mount();
        (
            Retained {
                slider: widget,
                tracks: self.1,
                duration: self.2,
                bookmarks: self.3,
                drag: None,
                cancelled: false,
            },
            (response, Interaction::default()),
        )
    }
    fn update(self, widget: &mut Retained) -> (DirtyFlags, Self::Response) {
        let (mut dirty, response) = self.0.update(&mut widget.slider);
        if !Arc::ptr_eq(&widget.tracks, &self.1)
            || widget.duration != self.2
            || !Arc::ptr_eq(&widget.bookmarks, &self.3)
        {
            widget.tracks = self.1;
            widget.duration = self.2;
            widget.bookmarks = self.3;
            dirty |= DirtyFlags::PAINT;
        }
        if !response.pressed() {
            widget.drag = None;
        }
        (
            dirty,
            (
                response,
                Interaction {
                    fine: widget.drag.as_ref().is_some_and(|d| d.fine),
                    cancelled: std::mem::take(&mut widget.cancelled),
                },
            ),
        )
    }
}

impl Widget for Retained {
    plico_tree::impl_widget_any!();

    fn hover_changed(&mut self, _: bool) -> bool {
        true
    }
    fn on_event(&mut self, cx: &mut EventCx<'_>, event: &UiEvent) -> EventResult {
        let UiEvent::Pointer(mut pointer) = *event else {
            return self.slider.on_event(cx, event);
        };
        let x = pointer.position.x;
        let fine = pointer.modifiers.contains(Modifiers::SHIFT);
        match pointer.phase {
            PointerPhase::Down
                if pointer.button == Some(PointerButton::Primary)
                    && pointer.properties.pointer_type != PointerType::Touch
                    && x.is_finite() =>
            {
                self.drag = Some(Drag {
                    pointer: x,
                    target: x,
                    fine,
                });
                self.cancelled = false;
            }
            PointerPhase::Move
                if let Some(drag) = &mut self.drag
                    && x.is_finite() =>
            {
                pointer.position.x = drag.advance(x, fine, cx.rect(), self.duration);
            }
            PointerPhase::Cancel => {
                self.cancelled = true;
                self.drag = None;
            }
            PointerPhase::Up => self.drag = None,
            _ => {}
        }
        let mut result = self.slider.on_event(cx, &UiEvent::Pointer(pointer));
        result.request_rebuild |= pointer.phase == PointerPhase::Move;
        result
    }
    fn taffy_style(&self) -> taffy::Style {
        self.slider.taffy_style()
    }
    fn focusable(&self) -> bool {
        self.slider.focusable()
    }
    fn focus_only_on_semantic_click(&self) -> bool {
        self.slider.focus_only_on_semantic_click()
    }
    fn pointer_cursor(&self) -> Option<CursorStyle> {
        self.slider.pointer_cursor()
    }
    fn interactive(&self) -> bool {
        self.slider.interactive()
    }
    fn layout(&mut self, cx: &mut LayoutCx<'_>, constraints: BoxConstraints) -> Size {
        self.slider.layout(cx, constraints)
    }
    fn paint(&self, cx: &mut PaintCx<'_>, scene: &mut Scene) {
        self.slider.paint(cx, scene);
        let rect = cx.rect();
        let length = rect.width() - 2. * super::INSET;
        if self.duration <= 0. || length <= 0. {
            return;
        }
        let accent =
            plico_tree::style::resolve_color(cx.theme(), plico_tree::Color::Literal(0xffba57));
        let mut last = f64::NEG_INFINITY;
        for &ms in self.bookmarks.iter() {
            let x = rect.x0 + super::INSET + length * (ms as f64 / 1000. / self.duration);
            if x - last < 4. || x > rect.x1 - super::INSET {
                continue;
            }
            last = x;
            let y = rect.center().y - 13.;
            let tick = Rect::new(x - 1.5, y - 3., x + 1.5, y + 3.);
            scene.fill(peniko::Fill::NonZero, Affine::IDENTITY, accent, None, &tick);
        }
        // Place ticks below the channel so the thumb stays unobscured.
        let color = plico_tree::style::resolve_color(cx.theme(), plico_tree::Color::Muted);
        let mut last = rect.x0;
        for chapter in &self.tracks.chapters {
            let at = chapter.start.as_secs_f64();
            if at == 0. || at >= self.duration {
                continue;
            }
            let x = rect.x0 + super::INSET + length * (at / self.duration);
            if x - last < 3. {
                continue;
            }
            last = x;
            let top = rect.center().y + 10.;
            let tick = Rect::new(x - 1., top, x + 1., top + 5.);
            scene.fill(peniko::Fill::NonZero, Affine::IDENTITY, color, None, &tick);
        }
    }
    fn set_numeric_value(&mut self, value: f64) -> EventResult {
        self.slider.set_numeric_value(value)
    }
    fn step_numeric_value(&mut self, increase: bool) -> EventResult {
        self.slider.step_numeric_value(increase)
    }
    fn accessibility(&self, cx: &AccessCx<'_>, node: &mut SemanticNode) {
        self.slider.accessibility(cx, node);
    }
}
