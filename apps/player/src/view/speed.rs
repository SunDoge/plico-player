use super::*;

#[component]
pub(super) fn selector(ui: &mut Ui<'_>, speed: Speed, width: f32) -> Option<Action> {
    let mut picked = Some(speed);
    let mut entries = Vec::with_capacity(Speed::PRESETS.len() + 2);
    for (value, label) in Speed::PRESETS {
        entries.push(SelectOption::new(Some(value), Some(value), label));
    }
    let custom_label;
    if !Speed::PRESETS.iter().any(|(v, _)| *v == speed) {
        custom_label = speed.label();
        entries.push(SelectOption::new(Some(speed), Some(speed), &custom_label));
    }
    entries.push(SelectOption::new(None::<Speed>, None, "Custom…"));
    select("Playback speed", &mut picked, &entries)
        .width(width)
        .show(ui)
        .then(|| picked.map_or(Action::CustomSpeed, Action::Speed))
}

fn parse(input: &str) -> Option<Speed> {
    let input = input.trim();
    let input = input.strip_suffix(['x', '×']).unwrap_or(input).trim();
    let (whole, fraction) = input.split_once('.').unwrap_or((input, ""));
    if fraction.len() > 2
        || !whole
            .bytes()
            .chain(fraction.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    Speed::from_factor(input.parse().ok()?)
}

impl PlayerView {
    #[component]
    pub(super) fn speed_dialog(&mut self, ui: &mut Ui<'_>) {
        let mut close = false;
        let mut chosen = None;
        let width = (ui.viewport_width() - 32.).clamp(200., 360.);
        let response = modal("Custom playback speed", self.speed_input.is_some())
            .width(width)
            .show(ui, |ui| {
                let Some(input) = &mut self.speed_input else {
                    return;
                };
                text("Playback speed").font_size(18.).weight(600).show(ui);
                let submit = text_input("Speed multiplier", input)
                    .width_full()
                    .placeholder(format!("Current speed: {}", self.settings.speed.label()))
                    .show(ui)
                    .submitted();
                let target = parse(input);
                let invalid = !input.trim().is_empty() && target.is_none();
                text("Enter 0.25 to 4 with up to two decimal places.")
                    .font_size(13.)
                    .color(if invalid { Color::Danger } else { Color::Muted })
                    .show(ui);
                row().gap(6.).width_full().show(ui, |ui| {
                    for rate in [Speed::MIN, Speed::NORMAL, Speed::TRIPLE, Speed::MAX] {
                        if button(rate.label()).key(rate).grow(1.).show(ui).clicked() {
                            chosen = Some(rate);
                        }
                    }
                });
                row()
                    .width_full()
                    .gap(8.)
                    .justify(Justify::End)
                    .show(ui, |ui| {
                        close = button("Cancel").ghost().show(ui).clicked();
                        let clicked = button("Apply")
                            .primary()
                            .disabled(target.is_none())
                            .show(ui)
                            .clicked();
                        if submit || clicked {
                            chosen = target;
                        }
                    });
            });
        if response.dismissed() || close || chosen.is_some() {
            self.speed_input = None;
            ui.request_rebuild();
            if let Some(speed) = chosen {
                self.pending = Some(Action::Speed(speed));
                self.notify(ui.now(), format!("Speed {}", speed.label()));
            }
        }
    }
}

#[test]
fn speed_entry_validates_cancel_and_submit() {
    for bad in ["0", "10", "1.025", "2.3.4", "1e0", "1xx", "NaN", "-1"] {
        assert_eq!(parse(bad), None);
    }
    assert_eq!(parse(".25×"), Some(Speed::MIN));
    let mut app = plico_tree::TreeTester::new(PlayerView::default());
    app.view_mut().apply(Action::CustomSpeed);
    app.source.request_rebuild();
    app.frame();
    app.type_text("4.1");
    app.press_key("Enter");
    assert!(app.view().speed_input.is_some());
    app.press_key("Escape");
    assert!(app.view().speed_input.is_none());
    assert_eq!(app.view().settings.speed, Speed::NORMAL);
    app.advance(Duration::from_millis(400));
    app.view_mut().apply(Action::CustomSpeed);
    app.source.request_rebuild();
    app.frame();
    app.type_text("1.37");
    app.press_key("Enter");
    assert!(app.view().speed_input.is_none());
    assert_eq!(app.view().settings.speed.factor(), 1.37);
}
