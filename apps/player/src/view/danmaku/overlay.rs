use super::{timeline::ROW_HEIGHT, *};
use plico::drawing::{Affine, Rect};
use plico_renderer::{Scene, style::TextAlign, text::layout_text_styled_overflow};
use plico_tree::{BoxConstraints, DirtyFlags, LayoutCx, PaintCx, Size, Widget, WidgetSpec};

struct Overlay {
    track: Arc<Track>,
    size: [u32; 2],
    position: Duration,
    anchor: Duration,
    rate: f64,
    opacity: u8,
    delay: i32,
}

impl Display {
    pub(in crate::view) fn show(&self, ui: &mut Ui<'_>, state: &Snapshot, frame: &Picture) {
        if self.visible
            && let Some(track) = &self.track
        {
            ui.widget(Overlay {
                track: track.clone(),
                size: frame.dimensions(),
                position: state.position,
                anchor: ui.now(),
                rate: if state.state == State::Playing && !state.buffering {
                    state.speed.factor()
                } else {
                    0.
                },
                opacity: self.opacity,
                delay: self.delay,
            });
        }
    }
}

impl Overlay {
    // Interpolate between decoder snapshots but never run ahead during a stall.
    fn clock(&self, now: Duration) -> (f64, bool) {
        let dt = now.saturating_sub(self.anchor).as_secs_f64();
        let at =
            self.position.as_secs_f64() + dt.min(0.12) * self.rate - f64::from(self.delay) / 1000.;
        (at, self.rate > 0. && dt < 0.12)
    }
}

impl WidgetSpec for Overlay {
    type Widget = Self;
    type Response = ();
    fn explicit_key(&self) -> Option<plico_tree::Key> {
        Some(plico_tree::Key::of("danmaku"))
    }
    fn mount(self) -> (Self, ()) {
        (self, ())
    }
    fn update(mut self, old: &mut Self) -> (DirtyFlags, ()) {
        if self.position == old.position && self.rate == old.rate {
            if Arc::ptr_eq(&self.track, &old.track)
                && self.size == old.size
                && self.opacity == old.opacity
                && self.delay == old.delay
            {
                return (DirtyFlags::empty(), ());
            }
            self.anchor = old.anchor;
        }
        *old = self;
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
    fn layout(&mut self, _: &mut LayoutCx<'_>, bounds: BoxConstraints) -> Size {
        bounds.min
    }
    fn paint(&self, cx: &mut PaintCx<'_>, scene: &mut Scene) {
        let bounds = cx.rect();
        let [w, h] = self.size.map(f64::from);
        if w == 0. || h == 0. || bounds.is_zero_area() {
            return;
        }
        let scale = (bounds.width() / w).min(bounds.height() / h);
        let area = Rect::from_center_size(bounds.center(), (w * scale, h * scale));
        let (at, animate) = self.clock(cx.now());
        let items = self.track.window(at);
        if items.is_empty() {
            return;
        }
        let row = area.height() * ROW_HEIGHT;
        let alpha = (u16::from(self.opacity) * 255 / 100) as u8;
        scene.push_clip_layer(Affine::IDENTITY, &area);
        for comment in items {
            if comment.x(at, comment.width()).is_none() {
                continue;
            }
            let [r, g, b] = comment.color;
            let size = (comment.size * area.height() / 720.).max(1.) as f32;
            let shape = |cx: &mut PaintCx<'_>, color| {
                layout_text_styled_overflow(
                    cx.text(),
                    comment.text.clone(),
                    size,
                    600.,
                    false,
                    0.,
                    None,
                    TextAlign::Start,
                    color,
                    Arc::from([]),
                    None,
                    None,
                    false,
                )
            };
            let layout = shape(cx, [r, g, b, alpha]);
            let width = f64::from(layout.width()).max(1.);
            let height = f64::from(layout.height()).max(1.);
            let zoom = (comment.width() * area.width() / width)
                .min(row / height)
                .min(1.);
            let Some(x) = comment.x(at, width * zoom / area.width()) else {
                continue;
            };
            let x = area.x0 + x * area.width();
            let y = area.y0 + area.height() * comment.center_y() - height * zoom * 0.5;
            let edge = comment.edge();
            let shadow = shape(cx, [edge, edge, edge, alpha]);
            for (layout, offset) in [(shadow, 1.), (layout, 0.)] {
                let glyphs = cx.text().glyph_scene(&layout);
                scene.append_cached_scene(
                    (*glyphs).clone(),
                    Affine::translate((x + offset, y + offset)) * Affine::scale(zoom),
                );
            }
        }
        scene.pop_layer();
        if animate {
            cx.repaint_next_frame();
        }
    }
}

#[test]
fn clock_follows_speed_pause_and_seek_without_running_through_a_stall() {
    let mut layer = Overlay {
        track: Arc::new(Track::parse("<i><d p='0,1,25,255'>A</d></i>").unwrap()),
        size: [1280, 720],
        position: Duration::from_secs(3),
        anchor: Duration::from_secs(1),
        rate: 2.,
        delay: 500,
        opacity: 90,
    };
    assert_eq!(layer.clock(Duration::from_millis(1050)), (2.6, true));
    assert_eq!(layer.clock(Duration::from_secs(10)), (2.74, false));
    layer.rate = 0.;
    assert_eq!(layer.clock(Duration::from_secs(11)), (2.5, false));
    layer.position = Duration::ZERO;
    assert_eq!(layer.clock(Duration::from_secs(12)), (-0.5, false));
}
