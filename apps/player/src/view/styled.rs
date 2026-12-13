use crate::subtitles::Lane;
use crate::subtitles::Layer;
use peniko::{ImageAlphaType, ImageBrush, ImageData, ImageFormat};
use plico::drawing::Affine;
use plico_tree::{BoxConstraints, DirtyFlags, LayoutCx, PaintCx, Scene, Size, Widget, WidgetSpec};
use std::sync::Arc;

pub(super) struct Overlay {
    pub layer: Arc<Layer>,
    pub style: crate::subtitles::Style,
    pub lane: Lane,
    pub reserve_controls: bool,
}

impl WidgetSpec for Overlay {
    type Widget = Self;
    type Response = ();
    fn explicit_key(&self) -> Option<plico_tree::Key> {
        Some(plico_tree::Key::of(("styled", self.lane as usize)))
    }
    fn mount(self) -> (Self, ()) {
        (self, ())
    }
    fn update(self, widget: &mut Self) -> (DirtyFlags, ()) {
        if Arc::ptr_eq(&self.layer, &widget.layer)
            && self.style == widget.style
            && self.lane == widget.lane
            && self.reserve_controls == widget.reserve_controls
        {
            return (DirtyFlags::empty(), ());
        }
        *widget = self;
        (DirtyFlags::PAINT, ())
    }
}

impl Widget for Overlay {
    plico_tree::impl_widget_any!();

    fn taffy_style(&self) -> taffy::Style {
        taffy::Style {
            position: taffy::Position::Absolute,
            size: taffy::prelude::percent(1.),
            ..Default::default()
        }
    }
    fn layout(&mut self, _: &mut LayoutCx<'_>, constraints: BoxConstraints) -> Size {
        constraints.min
    }
    fn paint(&self, cx: &mut PaintCx<'_>, scene: &mut Scene) {
        let Some(transform) = self.transform(cx.rect()) else {
            return;
        };
        for run in &self.layer.runs {
            let [width, height] = run.bitmap.dimensions();
            let image = ImageData {
                data: run.bitmap.pixel_blob(),
                format: ImageFormat::Rgba8,
                alpha_type: ImageAlphaType::Alpha,
                width,
                height,
            };
            let [x, y] = run.offset.map(f64::from);
            scene.draw_image(
                ImageBrush {
                    image: &image,
                    sampler: Default::default(),
                },
                transform * Affine::translate((x, y)),
            );
        }
    }
}

impl Overlay {
    /// Share letterboxing and user placement between the screen and saved frames.
    pub(super) fn transform(&self, bounds: plico::drawing::Rect) -> Option<Affine> {
        let [w, h] = self.layer.size.map(f64::from);
        let scale = (bounds.width() / w).min(bounds.height() / h);
        if scale <= 0. || !scale.is_finite() || self.layer.runs.is_empty() {
            return None;
        }
        let origin = bounds.center() - plico::drawing::Point::new(w * scale / 2., h * scale / 2.);
        let transform = Affine::translate(origin) * Affine::scale(scale);
        // libass has already applied the user's settings. Keep the relative
        // positions of separate PGS objects by scaling the composition as one.
        let transform = if self.layer.bitmap_layout || self.lane == Lane::Secondary {
            let (mut left, mut top, mut right, mut bottom) = (w, h, 0_f64, 0_f64);
            for run in &self.layer.runs {
                let [x, y] = run.offset.map(f64::from);
                let [width, height] = run.bitmap.dimensions().map(f64::from);
                left = left.min(x);
                top = top.min(y);
                right = right.max(x + width);
                bottom = bottom.max(y + height);
            }
            let zoom = (if self.layer.bitmap_layout {
                f64::from(self.style.scale) / 100.
            } else {
                1.0_f64
            })
            .min(w / (right - left))
            .min(h / (bottom - top));
            let x = ((left + right) * 0.5 * (1. - zoom))
                .max(-left * zoom)
                .min(w - right * zoom);
            let y = match self.lane {
                Lane::Primary => bottom * (1. - zoom) - h * f64::from(self.style.lift) / 100.,
                // Move the group as one, preserving offsets between styled runs.
                Lane::Secondary => h * (0.06 + f64::from(self.style.lift) / 100.) - top * zoom,
            }
            .max(-top * zoom)
            .min(h - bottom * zoom);
            transform * Affine::translate((x, y)) * Affine::scale(zoom)
        } else {
            transform
        };
        // Reserve stable clearance even while floating controls fade in/out.
        // Account for existing black bars before moving plain text.
        if self.reserve_controls {
            let mut top = bounds.y1;
            let mut bottom = bounds.y0;
            for run in &self.layer.runs {
                let y = f64::from(run.offset[1]);
                top = top.min((transform * plico::drawing::Point::new(0., y)).y);
                bottom = bottom.max(
                    (transform
                        * plico::drawing::Point::new(
                            0.,
                            y + f64::from(run.bitmap.dimensions()[1]),
                        ))
                    .y,
                );
            }
            let dy = match self.lane {
                Lane::Primary => (bounds.y1 - 108. - bottom).min(0.).max(bounds.y0 - top),
                Lane::Secondary => (bounds.y0 + 68. - top).max(0.).min(bounds.y1 - bottom),
            };
            return Some(Affine::translate((0., dy)) * transform);
        }
        Some(transform)
    }
}
