use super::*;

pub(super) const DEFAULT_WIDTH: u16 = 272;
pub(super) const MAX_WIDTH: u16 = 520;
const GAP: f32 = 8.;
pub(super) const MIN_STAGE: f32 = 400.;

// The focus stroke extends 2.5 DIP outside the control. Keep its antialiased
// edge inside the scroll clip, including the first and last rows.
pub(super) const FOCUS_SPACE: f32 = 4.;

pub(super) fn scroller() -> plico_tree::widgets::Scroll {
    scroll().padding_left(FOCUS_SPACE).padding_y(FOCUS_SPACE)
}

pub(super) fn list_panel(width: f32) -> plico_tree::widgets::Flex {
    column().width(width).height_full().padding(FOCUS_SPACE)
}

impl PlayerView {
    #[component]
    pub(super) fn workspace(&mut self, ui: &mut Ui<'_>, state: &Snapshot, width: f32) {
        if self.panel.is_none() {
            column()
                .width(width)
                .height_full()
                .show(ui, |ui| self.stage(ui, state));
            return;
        }
        let min = f32::from(DEFAULT_WIDTH);
        if width < MIN_STAGE + GAP + min {
            self.sidebar(ui, state, width, true);
            return;
        }

        // Keep the preferred width across temporary window constraints.
        let left = self.settings.sidebar_left;
        let max = f32::from(MAX_WIDTH).min(width - GAP - MIN_STAGE);
        let panel_width = f32::from(self.settings.sidebar_width).clamp(min, max);
        let mut value = panel_width;
        let split = split_pane(&mut value)
            .fill()
            .gap(GAP)
            .reset(min)
            .aria_label("Resize sidebar");
        let split = if left {
            split.limits(SplitLimits {
                first_min: min,
                first_max: max,
                second_min: MIN_STAGE,
                ..Default::default()
            })
        } else {
            split.second().limits(SplitLimits {
                first_min: MIN_STAGE,
                second_min: min,
                second_max: max,
                ..Default::default()
            })
        };
        // SplitPane declares its two panes sequentially. Both can dispatch
        // actions to this player, so borrow only for each declaration.
        let view = std::cell::RefCell::new(&mut *self);
        let video = |ui: &mut Ui<'_>| view.borrow_mut().stage(ui, state);
        let panel = |ui: &mut Ui<'_>| view.borrow_mut().sidebar(ui, state, panel_width, false);
        let changed = if left {
            split.show(ui, panel, video)
        } else {
            split.show(ui, video, panel)
        };
        if changed {
            self.pending = Some(Action::Settings(settings::Settings {
                sidebar_width: value.round() as u16,
                ..self.settings
            }));
        }
    }

    #[component]
    fn sidebar(&mut self, ui: &mut Ui<'_>, state: &Snapshot, panel_width: f32, narrow: bool) {
        let action = match self.panel {
            Some(Panel::Danmaku) => self.danmaku.panel(ui, panel_width, self.wake.clone()),
            Some(Panel::Chapters) => chapters::panel(ui, state, panel_width),
            Some(Panel::Bookmarks) => self.bookmarks.panel(ui, state, panel_width),
            Some(Panel::Playlist) => self.list.panel(
                ui,
                panel_width,
                state.position,
                &self.history,
                self.settings.resume,
            ),
            Some(Panel::Settings) => settings::panel(
                ui,
                self.settings,
                &self.sleep,
                self.capture.folder.as_deref(),
                panel_width,
            ),
            Some(Panel::Recent) => recent::panel(ui, &self.history, panel_width),
            Some(Panel::Video) => video::panel(ui, state, panel_width),
            Some(Panel::Transcript) => self.transcript.panel(ui, state, panel_width),
            Some(Panel::Tracks) => tracks::panel(
                ui,
                state,
                panel_width,
                self.settings.caption_style,
                &self.outputs,
                &self.list,
            ),
            Some(Panel::Equalizer) => equalizer::panel(
                ui,
                &mut self.eq_presets,
                self.settings,
                state.replay_levels,
                panel_width,
            ),
            Some(Panel::Info) => info::panel(ui, state, panel_width, self.path.as_deref()),
            None => None,
        };
        if let Some(action) = action {
            if narrow
                && matches!(
                    action,
                    Action::Select(_) | Action::SelectAt(..) | Action::Seek { .. }
                )
            {
                self.panel = None;
            }
            self.pending = Some(action);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use plico_renderer::{
        Point, PointerButton, PointerEvent, PointerPhase, PointerProperties, UiEvent,
    };
    use plico_tree::{Size, TreeTester};

    #[track_caller]
    fn divider(app: &TreeTester<PlayerView>) -> f32 {
        let [x, _, right, _] = app.find("Resize sidebar").unwrap().bounds;
        (x + right) / 2.
    }

    #[test]
    fn sidebar_switches_sides_resizes_and_preserves_preference_when_constrained() {
        let mut app = TreeTester::with_viewport(PlayerView::default(), Size::new(960., 620.));
        app.view_mut().apply(Action::Panel(Panel::Settings));
        app.source.request_rebuild();
        app.frame();
        assert_eq!(divider(&app), 668.);
        let [left, ..] = app.find("Pause video when hidden").unwrap().bounds;
        assert!(left >= divider(&app) + GAP / 2. + FOCUS_SPACE);
        for (phase, x) in [
            (PointerPhase::Down, 668.),
            (PointerPhase::Move, 560.),
            (PointerPhase::Up, 560.),
        ] {
            let event = PointerEvent {
                phase,
                position: Point { x, y: 132. },
                button: Some(PointerButton::Primary),
                buttons: u32::from(phase != PointerPhase::Up),
                modifiers: Modifiers::empty(),
                properties: PointerProperties::default(),
            };
            app.source.dispatch(&mut app.text, UiEvent::Pointer(event));
            app.frame();
        }
        assert_eq!(app.view().settings.sidebar_width, 380);
        assert_eq!(divider(&app), 560.);
        app.click("Settings section");
        app.click("Window & video");
        app.click("Sidebar on left");
        assert!(app.view().settings.sidebar_left);
        assert_eq!(divider(&app), 400.);
        app.resize(740, 620);
        assert_eq!(divider(&app), 320.);
        app.resize(480, 480);
        assert!(app.find("Resize sidebar").is_none());
        assert!(app.has_text("Settings"));
        app.resize(960, 620);
        assert_eq!(divider(&app), 400.);
        app.click_point(400., 130.);
        app.press_key("End");
        assert_eq!(app.view().settings.sidebar_width, 520);
        app.advance(Duration::from_secs(1));
        app.click_point(540., 130.);
        app.click_point(540., 130.);
        assert_eq!(app.view().settings.sidebar_width, DEFAULT_WIDTH);
        assert_eq!(divider(&app), 292.);
    }
}
