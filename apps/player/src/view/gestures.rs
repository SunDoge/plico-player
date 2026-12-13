//! Transparent input region clipped to the media stage. All deadlines use
//! the tree clock so a paused player can sleep between clicks.
mod crop;
mod menu;
mod scroll;
use super::*;
use plico_renderer::{
    Point, PointerButton, PointerEvent, PointerPhase, Scene, UiEvent, WHEEL_LINE_DELTA,
};
use plico_tree::{
    BoxConstraints, DirtyFlags, EventCx, EventResult, LayoutCx, PaintCx, Size, Widget, WidgetSpec,
};
pub(super) use scroll::WheelAction;

const FAST_FORWARD: Duration = Duration::from_millis(420);
const DOUBLE: Duration = Duration::from_millis(280);
pub(super) const SHOW_CONTROLS: Duration = Duration::from_secs(2);
const SHOW_NOTICE: Duration = Duration::from_millis(850);

#[derive(Clone, Copy, Default, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) enum ClickAction {
    #[default]
    Off,
    Toggle,
    Fullscreen,
    SeekSides,
}

impl ClickAction {
    pub const OPTIONS: [(Self, &'static str); 4] = [
        (Self::Toggle, "Play / pause"),
        (Self::Fullscreen, "Toggle fullscreen"),
        (Self::SeekSides, "Seek left / right"),
        (Self::Off, "Off"),
    ];
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct InputConfig {
    single: ClickAction,
    double: ClickAction,
    vertical: WheelAction,
    horizontal: WheelAction,
    pub interval: u8,
}

impl From<&settings::Settings> for InputConfig {
    fn from(settings: &settings::Settings) -> Self {
        Self {
            single: settings.single_click,
            double: settings.double_click,
            vertical: settings.vertical_wheel,
            horizontal: settings.horizontal_wheel,
            interval: settings.seek_seconds,
        }
    }
}

#[derive(Default)]
struct Input {
    immersive: bool,
    pinned: bool,
    idle: bool,
    keyboard: bool,
    press: Option<PointerEvent>,
    can_accelerate: bool,
    accelerate_at: Option<Duration>,
    accelerated: bool,
    click: Option<(PointerEvent, Duration, Activation)>,
    activation: Activation,
    scroll: scroll::Scroll,
    timeline: Option<scroll::Timeline>,
    pinch: Option<f64>,
    last_pointer: Option<Point>,
    dimensions: Option<[u32; 2]>,
    zoom_percent: u16,
    config: InputConfig,
    dragging: bool,
    crop_enabled: bool,
    crop_drag: Option<crop::Drag>,
    crop_result: Option<[[f64; 2]; 2]>,
    navigation: Option<Navigation>,
    reveal_until: Duration,
}

#[derive(Clone, Copy, Default)]
enum Activation {
    #[default]
    None,
    Toggle,
    Fullscreen,
    Seek {
        forward: bool,
    },
}

impl ClickAction {
    fn at(self, x: f64, cx: &EventCx<'_>) -> Activation {
        match self {
            Self::Off => Activation::None,
            Self::Toggle => Activation::Toggle,
            Self::Fullscreen => Activation::Fullscreen,
            Self::SeekSides => {
                let offset = x - cx.rect().center().x;
                if offset.abs() < cx.rect().width() / 6. {
                    Activation::Toggle
                } else {
                    Activation::Seek {
                        forward: offset > 0.,
                    }
                }
            }
        }
    }
}

impl Input {
    // Convert from stage coordinates into the aspect-fitted picture. Exclude
    // letterboxing so dragging by a pixel moves the image by a pixel.
    fn picture_size(&self, rect: plico::drawing::Rect) -> [f64; 2] {
        let [w, h] = self
            .dimensions
            .unwrap_or([1, 1])
            .map(|n| f64::from(n.max(1)));
        let scale = (rect.width() / w).min(rect.height() / h);
        [(w * scale).max(1.), (h * scale).max(1.)]
    }

    fn pointer(&mut self, ev: PointerEvent, now: Duration, cx: &EventCx<'_>) -> EventResult {
        self.last_pointer = Some(ev.position);
        self.idle = false;
        if self.crop_pointer(ev, cx) {
            self.reveal_until = now + SHOW_CONTROLS;
            return EventResult::REBUILD;
        }
        let primary = ev.button == Some(PointerButton::Primary);
        match ev.phase {
            PointerPhase::Down if primary => {
                self.scroll.cancel();
                self.keyboard = false;
                self.reveal_until = now + SHOW_CONTROLS;
                self.accelerated = false;
                self.accelerate_at =
                    (self.can_accelerate && self.click.is_none() && ev.modifiers.is_empty())
                        .then_some(now + FAST_FORWARD);
                self.press = Some(ev);
                self.dragging = false;
                // Freeze the first click while the second press is held.
                if let Some((last, deadline, single)) = self.click
                    && (last.properties.id != ev.properties.id
                        || last.properties.pointer_type != ev.properties.pointer_type
                        || now > deadline
                        || !near(last.position, ev.position))
                {
                    self.activation = single;
                    self.click = None;
                }
            }
            PointerPhase::Move => {
                self.keyboard = false;
                if let Some(down) = self.press
                    && down.properties.id == ev.properties.id
                    && (self.dragging || !near(down.position, ev.position))
                {
                    self.click = None;
                    self.accelerate_at = None;
                    if self.zoom_percent > 100 {
                        let [w, h] = self.picture_size(cx.rect());
                        let delta = self.navigation.get_or_insert_default();
                        delta.drag[0] += (ev.position.x - down.position.x) / w;
                        delta.drag[1] += (ev.position.y - down.position.y) / h;
                        self.dragging = true;
                        self.press = Some(ev);
                    } else {
                        self.press = None;
                        if self.accelerated {
                            self.accelerated = false;
                            self.reveal_until = now + SHOW_CONTROLS;
                            return EventResult::REBUILD;
                        }
                    }
                }
                let visible = self.reveal_until > now;
                self.reveal_until = now + SHOW_CONTROLS;
                if !self.dragging && (!self.immersive || visible) {
                    return EventResult::HANDLED;
                }
            }
            PointerPhase::Up if primary => {
                self.accelerate_at = None;
                let accelerated = std::mem::take(&mut self.accelerated);
                if let Some(down) = self.press.take()
                    && !std::mem::take(&mut self.dragging)
                    && !accelerated
                    && down.properties.id == ev.properties.id
                    && near(down.position, ev.position)
                {
                    if self.click.take().is_some() {
                        self.activation = self.config.double.at(ev.position.x, cx);
                    } else {
                        let single = self.config.single.at(ev.position.x, cx);
                        if self.config.double == ClickAction::Off {
                            self.activation = single;
                        } else {
                            self.click = Some((ev, now + DOUBLE, single));
                        }
                    }
                }
            }
            PointerPhase::Leave | PointerPhase::Cancel => {
                if self.press.is_some() {
                    self.click = None;
                }
                self.dragging = false;
                self.accelerated = false;
                self.accelerate_at = None;
                self.press = None;
            }
            _ => return EventResult::IGNORED,
        }
        EventResult::REBUILD
    }

    fn response(&mut self, now: Duration) -> Response {
        let mut deadline = None;
        if let Some((_, at, single)) = self.click
            && self.press.is_none()
        {
            if now >= at {
                self.click = None;
                self.activation = single;
            } else {
                deadline = Some(at);
            }
        }
        if !self.can_accelerate || self.press.is_none() || self.dragging || self.crop_drag.is_some()
        {
            self.accelerate_at = None;
            if self.accelerated && !self.dragging {
                self.press = None;
            }
            self.accelerated = false;
        }
        if let Some(at) = self.accelerate_at {
            if now >= at {
                self.accelerated = true;
                self.accelerate_at = None;
            } else {
                deadline = Some(at);
            }
        }
        let mut response = Response {
            accelerated: self.accelerated,
            navigation: self.navigation.take(),
            crop: self.crop_result.take(),
            deadline,
            reveal_until: self.reveal_until,
            hold: self.keyboard || self.pinned || self.press.is_some(),
            ..Default::default()
        };
        self.scroll.sample(now, &mut response);
        match std::mem::take(&mut self.activation) {
            Activation::Toggle => response.toggle = true,
            Activation::Fullscreen => response.fullscreen = true,
            Activation::Seek { forward } => {
                if let Some(timeline) = self.timeline {
                    let step = Duration::from_secs(timeline.interval.into());
                    response.seek = Some(if forward {
                        timeline
                            .position
                            .saturating_add(step)
                            .min(timeline.duration)
                    } else {
                        timeline.position.saturating_sub(step)
                    });
                }
            }
            Activation::None => {}
        }
        response
    }
}

fn near(a: Point, b: Point) -> bool {
    (a.x - b.x).hypot(a.y - b.y) <= 6.
}

impl Widget for Input {
    fn pointer_cursor(&self) -> Option<plico::CursorStyle> {
        if self.idle {
            Some(plico::CursorStyle::Hidden)
        } else {
            (self.zoom_percent > 100).then_some(plico::CursorStyle::Grab)
        }
    }

    fn captured_cursor(&self) -> Option<plico::CursorStyle> {
        if self.crop_drag.is_some() {
            return Some(plico::CursorStyle::Crosshair);
        }
        (self.zoom_percent > 100).then_some(plico::CursorStyle::Grabbing)
    }

    plico_tree::impl_widget_any!();

    fn interactive(&self) -> bool {
        true
    }

    // Tab can reveal a hidden transport. Keep it mounted while focus moves
    // through the buttons, until pointer input returns to the video.
    fn focusable(&self) -> bool {
        self.immersive
    }

    fn focus_on_pointer(&self) -> bool {
        false
    }

    fn rebuild_on_focus(&self) -> bool {
        true
    }

    fn focus_changed(&mut self, focused: bool) -> DirtyFlags {
        self.keyboard |= focused;
        DirtyFlags::empty()
    }

    fn taffy_style(&self) -> taffy::Style {
        taffy::Style {
            position: taffy::Position::Absolute,
            size: taffy::Size {
                width: taffy::Dimension::percent(1.),
                height: taffy::Dimension::percent(1.),
            },
            ..Default::default()
        }
    }

    fn layout(&mut self, _: &mut LayoutCx<'_>, bounds: BoxConstraints) -> Size {
        bounds.min
    }
    fn paint(&self, cx: &mut PaintCx<'_>, scene: &mut Scene) {
        if let Some(drag) = self.crop_drag {
            drag.paint(scene, cx.rect(), self.picture_size(cx.rect()));
        }
    }

    fn on_event(&mut self, cx: &mut EventCx<'_>, event: &UiEvent) -> EventResult {
        match event {
            UiEvent::Pointer(ev) => self.pointer(*ev, cx.now(), cx),
            UiEvent::Wheel(_) if self.crop_drag.is_some() => EventResult::HANDLED,
            UiEvent::Wheel(ev) if ev.delta_y.is_finite() && ev.delta_x.is_finite() => {
                self.idle = false;
                self.reveal_until = cx.now() + SHOW_CONTROLS;
                if ev.delta_x != 0. || ev.delta_y != 0. {
                    self.click = None;
                }
                self.wheel(ev, cx)
            }
            UiEvent::Gesture(plico_renderer::GestureEvent::Pinch {
                position,
                delta,
                phase,
            }) => self.pinch(*position, *delta, *phase, cx),
            _ => EventResult::IGNORED,
        }
    }
}

#[derive(Default)]
pub(super) struct Response {
    accelerated: bool,
    pub(super) hold: bool,
    pub(super) toggle: bool,
    pub(super) fullscreen: bool,
    pub(super) volume: i16,
    pub(super) seek: Option<Duration>,
    preview: Option<Duration>,
    crop: Option<[[f64; 2]; 2]>,
    pub(super) navigation: Option<Navigation>,
    pub(super) deadline: Option<Duration>,
    pub(super) reveal_until: Duration,
}

pub(super) enum Stage {
    Main { hold_enabled: bool },
    Pip,
}

#[component]
pub(super) fn region(
    ui: &mut Ui<'_>,
    immersive: bool,
    state: &Snapshot,
    interacting: bool,
    config: InputConfig,
    stage: Stage,
    glass: bool,
) -> Response {
    let (id, mut input) = ui.widget(Region {
        now: ui.now(),
        timeline: state
            .duration
            .filter(|d| state.seekable && !d.is_zero() && !interacting)
            .map(|duration| scroll::Timeline {
                position: state.position,
                duration,
                interval: config.interval,
            }),
        immersive,
        pinned: interacting || !state.wants_playback || state.buffering,
        can_accelerate: matches!(stage, Stage::Main { hold_enabled: true })
            && state.frame.is_some()
            && state.wants_playback
            && !interacting
            && !ui.window_occluded(),
        crop_enabled: matches!(stage, Stage::Main { .. }) && state.frame.is_some() && !interacting,
        dimensions: state.frame.as_ref().map(Picture::dimensions),
        zoom_percent: state.geometry.zoom.percent(),
        config,
    });
    // Popups are portals outside the bar bounds. A pointer over them should
    // not time out just because it left the original trigger.
    if immersive {
        let pointer = ui.pointer_position();
        // After a file change or resume, the new input node has not seen a
        // hit test yet. A stale pointer alone is not evidence of a popup.
        let moved = ui.local(
            || pointer,
            |initial, _| {
                if *initial != pointer {
                    *initial = None;
                }
                pointer.is_some() && initial.is_none()
            },
        );
        input.hold |= moved && !ui.is_hovered(id);
    }
    if let Some(position) = input.preview {
        let message = format!(
            "{} / {}",
            clock_text(position),
            clock_text(state.duration.unwrap_or_default())
        );
        notice(ui, immersive, &message, glass);
    }
    if let Some(at) = input.deadline {
        ui.request_rebuild_at(at);
    }
    if immersive && ui.now() < input.reveal_until {
        ui.request_rebuild_at(input.reveal_until);
    }
    input
}

struct Region {
    can_accelerate: bool,
    crop_enabled: bool,
    timeline: Option<scroll::Timeline>,
    now: Duration,
    immersive: bool,
    pinned: bool,
    dimensions: Option<[u32; 2]>,
    zoom_percent: u16,
    config: InputConfig,
}

impl WidgetSpec for Region {
    type Widget = Input;
    type Response = Response;
    fn mount(self) -> (Input, Response) {
        let mut input = Input::default();
        let (_, response) = self.update(&mut input);
        (input, response)
    }
    fn update(self, input: &mut Input) -> (DirtyFlags, Response) {
        // One deadline for both the pointer and transport, including resume
        // after a keyboard pause without any intervening pointer movement.
        if self.immersive && (!input.immersive || input.pinned != self.pinned) {
            input.reveal_until = self.now + SHOW_CONTROLS;
        }
        if self.timeline.is_none() {
            input.scroll.cancel_seek();
        }
        if !self.crop_enabled && input.crop_drag.take().is_some() {
            input.press = None;
        }
        input.can_accelerate = self.can_accelerate;
        input.crop_enabled = self.crop_enabled;
        input.timeline = self.timeline;
        input.immersive = self.immersive;
        input.pinned = self.pinned;
        input.dimensions = self.dimensions;
        input.zoom_percent = self.zoom_percent;
        if input.config != self.config {
            input.click = None;
            input.scroll.cancel();
            input.config = self.config;
        }
        if self.dimensions.is_none() {
            input.pinch = None;
        }
        let response = input.response(self.now);
        input.idle = self.immersive && !response.hold && self.now >= response.reveal_until;
        (DirtyFlags::empty(), response)
    }
}

impl PlayerView {
    pub(super) fn playback_feedback(&mut self, now: Duration, state: &Snapshot) {
        use crate::playback::TrackCycle;
        let track = match self.feedback.take() {
            None => return,
            Some(crate::playback::Feedback::Position(at)) => {
                return self.notify(now, jump::timestamp(at));
            }
            Some(crate::playback::Feedback::SkippedFile) => {
                return self.notify(now, "Skipped unreadable file".into());
            }
            Some(crate::playback::Feedback::AngleUnavailable) => {
                return self.notify(now, "Saved angle unavailable · Using default video".into());
            }
            Some(crate::playback::Feedback::Track(track)) => track,
        };
        let (name, label, hidden) = match track {
            TrackCycle::Audio => (
                "Audio",
                tracks::audio_options(state)
                    .find(|(id, _)| *id == state.audio)
                    .map(|(_, label)| label),
                false,
            ),
            TrackCycle::Subtitle(lane) => {
                let name = if lane == Lane::Primary {
                    "Subtitles"
                } else {
                    "Secondary subtitles"
                };
                let selected = state.subtitle(lane).track;
                (
                    name,
                    tracks::subtitle_options(state, lane)
                        .find(|(id, _)| *id == selected)
                        .map(|(_, label)| label),
                    selected.is_some() && !self.visibility.shows(lane),
                )
            }
        };
        if let Some(label) = label {
            let status = if hidden { " (hidden)" } else { "" };
            self.notify(now, format!("{name}{status} · {label}"));
        }
    }

    pub(super) fn notify(&mut self, now: Duration, message: String) {
        self.notice = Some((now + SHOW_NOTICE, message));
    }

    #[component]
    pub(super) fn gestures(&mut self, ui: &mut Ui<'_>, floating: bool, state: &Snapshot) {
        let now = ui.now();
        let interacting = self.shortcut_search.is_some()
            || self.scrubbing.is_some()
            || self.jump.is_some()
            || self.url.is_some()
            || self.speed_input.is_some();
        let input = ui.keyed(self.input_epoch, |ui| {
            region(
                ui,
                floating,
                state,
                interacting,
                (&self.settings).into(),
                Stage::Main {
                    hold_enabled: self.settings.hold_speed.is_some(),
                },
                self.settings.glass_controls,
            )
        });
        self.pending_fast_forward = self
            .settings
            .hold_speed
            .filter(|rate| input.accelerated && rate.factor() > self.settings.speed.factor());
        self.controls_visible = input.hold || now < input.reveal_until;
        if let Some(points) = input.crop {
            if let Some(geometry) = state.geometry.select_region(points) {
                self.pending = Some(Action::Tool(VideoTool::VideoSettings(geometry)));
                self.notify(now, "Cropped · V to reset".into());
            }
        } else if input.fullscreen {
            self.pending = Some(Action::Fullscreen);
        } else if input.toggle {
            self.pending = Some(Action::Toggle);
        } else if let Some(delta) = input.navigation {
            if delta.steps != 0 || delta.target.is_some() {
                let percent = state.geometry.zoom.navigate(delta).percent();
                self.notify(now, format!("Zoom {percent}%"));
            }
            self.pending = Some(Action::Navigate(delta));
        } else if let Some(position) = input.seek {
            self.pending = Some(Action::Seek { position, now });
        } else if input.volume != 0 {
            let level = self.settings.volume.adjusted(input.volume);
            self.notify(now, format!("Volume {level}%"));
            self.pending = Some(Action::Volume(level));
        }
        if let Some(rate) = self.pending_fast_forward
            && input.preview.is_none()
        {
            notice(
                ui,
                floating,
                &format!("Fast forward · {}", rate.label()),
                self.settings.glass_controls,
            );
        } else if input.preview.is_some() {
            self.notice = None;
        } else if let Some((until, message)) = &self.notice
            && now < *until
        {
            ui.request_rebuild_at(*until);
            notice(ui, floating, message, self.settings.glass_controls);
        }
    }
}

#[component]
fn notice(ui: &mut Ui<'_>, floating: bool, message: &str, glass: bool) {
    column()
        .max_width(plico_tree::Length::Percent(90.))
        .absolute(16., if floating { 72. } else { 16. })
        .padding(10.)
        .show(ui, |ui| {
            controls::control_surface(ui, 14., glass);
            text(message)
                .ellipsis(true)
                .color(Color::Literal(0xffffff))
                .show(ui);
        });
}

#[cfg(test)]
mod tests;
