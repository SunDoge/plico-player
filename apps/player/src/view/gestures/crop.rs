use super::*;
use plico::drawing::{Affine, Rect};

#[derive(Clone, Copy)]
pub(super) struct Drag {
    start: [f64; 2],
    end: [f64; 2],
}

fn fitted(rect: Rect, [w, h]: [f64; 2]) -> Rect {
    let c = rect.center();
    Rect::new(c.x - w / 2., c.y - h / 2., c.x + w / 2., c.y + h / 2.)
}

fn relative(p: Point, fit: Rect) -> [f64; 2] {
    [(p.x - fit.x0) / fit.width(), (p.y - fit.y0) / fit.height()].map(|v| v.clamp(0., 1.))
}

impl Input {
    pub(super) fn crop_pointer(&mut self, ev: PointerEvent, cx: &EventCx<'_>) -> bool {
        let primary = ev.button == Some(PointerButton::Primary);
        if self.crop_enabled
            && ev.phase == PointerPhase::Down
            && primary
            && ev.modifiers == Modifiers::SHIFT
        {
            let start = relative(ev.position, fitted(cx.rect(), self.picture_size(cx.rect())));
            self.press = Some(ev);
            self.dragging = false;
            self.keyboard = false;
            self.click = None;
            self.scroll.cancel();
            self.crop_drag = Some(Drag { start, end: start });
            return true;
        }
        let Some(mut drag) = self.crop_drag else {
            return false;
        };
        if self
            .press
            .is_none_or(|p| p.properties.id != ev.properties.id)
        {
            return true;
        }
        let size = self.picture_size(cx.rect());
        drag.end = relative(ev.position, fitted(cx.rect(), size));
        match ev.phase {
            PointerPhase::Move => self.crop_drag = Some(drag),
            PointerPhase::Up if primary => {
                self.crop_drag = None;
                self.press = None;
                if (0..2).all(|i| (drag.end[i] - drag.start[i]).abs() * size[i] >= 12.) {
                    self.crop_result = Some([drag.start, drag.end]);
                }
            }
            PointerPhase::Cancel | PointerPhase::Leave => {
                self.crop_drag = None;
                self.press = None;
            }
            _ => {}
        }
        true
    }
}

impl Drag {
    pub(super) fn paint(self, scene: &mut Scene, rect: Rect, size: [f64; 2]) {
        let fit = fitted(rect, size);
        let [a, b] =
            [self.start, self.end].map(|p| (fit.x0 + p[0] * size[0], fit.y0 + p[1] * size[1]));
        let r = Rect::from_points(a, b);
        if r.width() < 1. || r.height() < 1. {
            return;
        }
        for mask in [
            Rect::new(fit.x0, fit.y0, fit.x1, r.y0),
            Rect::new(fit.x0, r.y1, fit.x1, fit.y1),
            Rect::new(fit.x0, r.y0, r.x0, r.y1),
            Rect::new(r.x1, r.y0, fit.x1, r.y1),
        ] {
            if mask.width() > 0. && mask.height() > 0. {
                scene.fill(
                    peniko::Fill::NonZero,
                    Affine::IDENTITY,
                    peniko::Color::from_rgba8(0, 0, 0, 155),
                    None,
                    &mask,
                );
            }
        }
        scene.stroke(
            &peniko::kurbo::Stroke::new(1.5),
            Affine::IDENTITY,
            peniko::Color::WHITE,
            None,
            &r,
        );
    }
}
