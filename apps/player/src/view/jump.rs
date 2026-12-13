use super::*;

pub(super) fn available(state: &Snapshot) -> bool {
    state.seekable && state.duration.is_some_and(|d| !d.is_zero()) && state.state != State::Failed
}

pub(super) struct Dialog {
    anchor: Duration,
    duration: Duration,
    input: String,
}

impl Dialog {
    pub(super) fn new(state: &Snapshot, anchor: Duration) -> Option<Self> {
        available(state).then(|| Self {
            anchor,
            duration: state.duration.unwrap(),
            input: String::new(),
        })
    }

    fn target(&self) -> Result<Duration, &'static str> {
        let value = self.input.trim();
        let outside = "Outside the duration of this file";
        let time = match value.as_bytes().first() {
            Some(b'+') => self.anchor.checked_add(parse_time(&value[1..])?),
            Some(b'-') => self.anchor.checked_sub(parse_time(&value[1..])?),
            _ => Some(parse_time(value)?),
        };
        time.filter(|t| *t <= self.duration).ok_or(outside)
    }
}

// Parse decimal seconds without floating-point rounding at millisecond boundaries.
fn parse_time(input: &str) -> Result<Duration, &'static str> {
    let invalid = "Enter seconds, mm:ss or h:mm:ss";
    let (whole, fraction) = input
        .split_once('.')
        .map_or((input, None), |(s, f)| (s, Some(f)));
    let mut seconds = 0_u64;
    for (index, part) in whole.split(':').enumerate() {
        if index > 2 || part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
            return Err(invalid);
        }
        let n = part.parse::<u64>().map_err(|_| invalid)?;
        if index > 0 && n >= 60 {
            return Err("Minutes and seconds after a colon must be below 60");
        }
        seconds = seconds
            .checked_mul(60)
            .and_then(|v| v.checked_add(n))
            .ok_or(invalid)?;
    }
    let millis = if let Some(f) = fraction {
        if !(1..=3).contains(&f.len()) || !f.bytes().all(|b| b.is_ascii_digit()) {
            return Err("Use one to three digits after the decimal point");
        }
        f.parse::<u32>().map_err(|_| invalid)? * 10_u32.pow(3 - f.len() as u32)
    } else {
        0
    };
    Ok(Duration::new(seconds, millis * 1_000_000))
}

pub(super) fn timestamp(time: Duration) -> String {
    format!("{}.{:03}", clock_text(time), time.subsec_millis())
}

impl PlayerView {
    #[component]
    pub(super) fn jump_dialog(&mut self, ui: &mut Ui<'_>) {
        let width = (ui.viewport_width() - 32.).clamp(200., 400.);
        let mut close = false;
        let mut seek = None;
        let response = modal("Jump to time", self.jump.is_some())
            .width(width)
            .show(ui, |ui| {
                let Some(dialog) = &mut self.jump else { return };
                text("Jump to time").font_size(18.).weight(600).show(ui);
                fmt!(
                    "{} / {}",
                    timestamp(dialog.anchor),
                    timestamp(dialog.duration)
                )
                .font_size(13.)
                .color(Color::Muted)
                .show(ui);
                let submit = text_input("Time", &mut dialog.input)
                    .width_full()
                    .placeholder("1:23.500, +30 or -10")
                    .show(ui)
                    .submitted();
                let target = dialog.target();
                if dialog.input.trim().is_empty() {
                    text("Use + or - to jump relative to the time above.")
                        .font_size(13.)
                        .color(Color::Muted)
                        .show(ui);
                } else {
                    match target {
                        Ok(at) => {
                            fmt!("Go to {}", timestamp(at)).font_size(13.).show(ui);
                        }
                        Err(message) => {
                            text(message).font_size(13.).color(Color::Danger).show(ui);
                        }
                    }
                }
                row()
                    .width_full()
                    .gap(8.)
                    .justify(Justify::End)
                    .show(ui, |ui| {
                        close = button("Cancel").ghost().show(ui).clicked();
                        let clicked = button("Jump")
                            .primary()
                            .disabled(target.is_err())
                            .show(ui)
                            .clicked();
                        if (submit || clicked)
                            && let Ok(at) = target
                        {
                            seek = Some(at);
                        }
                    });
            });
        if response.dismissed() || close || seek.is_some() {
            self.jump = None;
            ui.request_rebuild();
            if let Some(position) = seek {
                let now = ui.now();
                self.pending = Some(Action::Seek { position, now });
                self.notify(now, timestamp(position));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use plico_tree::TreeTester;

    fn dialog() -> Dialog {
        let snapshot = Snapshot {
            seekable: true,
            duration: Some(Duration::from_secs(90)),
            state: State::Paused,
            ..Default::default()
        };
        Dialog::new(&snapshot, Duration::from_millis(12_500)).unwrap()
    }

    #[test]
    fn timecodes_and_offsets_are_checked_before_seeking() {
        assert_eq!(
            parse_time("2:01:03.075"),
            Ok(Duration::from_millis(7_263_075))
        );
        assert_eq!(parse_time("65:00"), Ok(Duration::from_secs(3900)));
        for (input, ms) in [
            ("0", 0),
            (" 1:30 ", 90_000),
            ("+0:10.5", 23_000),
            ("-12.50", 0),
            ("1.007", 1007),
        ] {
            let d = Dialog {
                input: input.into(),
                ..dialog()
            };
            assert_eq!(d.target(), Ok(Duration::from_millis(ms)));
        }
        for input in [
            "",
            "-",
            "++2",
            "-12.501",
            "+78",
            "91",
            "1:60",
            "0:60:10",
            "1::2",
            "1.2.3",
            "NaN",
            "12.1234",
            "18446744073709551615:00",
        ] {
            let d = Dialog {
                input: input.into(),
                ..dialog()
            };
            assert!(d.target().is_err(), "{input}");
        }
    }

    #[test]
    fn jump_window_handles_keyboard_focus_cancel_and_reopen() {
        let mut app = TreeTester::new(PlayerView::default());
        app.view_mut().jump = Some(dialog());
        app.source.request_rebuild();
        app.frame();
        app.type_text("95");
        assert_eq!(app.view().jump.as_ref().unwrap().input, "95");
        app.press_key("Enter");
        assert!(app.has_text("Outside the duration of this file"));
        assert!(app.view().jump.is_some());
        app.press_key("Escape");
        assert!(app.view().jump.is_none());
        assert!(app.view().notice.is_none());
        app.advance(Duration::from_millis(400));
        app.view_mut().jump = Some(dialog());
        app.source.request_rebuild();
        app.frame();
        app.type_text("-2.25");
        assert!(app.has_text("Go to 0:10.250"));
        app.press_key("Enter");
        assert!(app.view().jump.is_none());
        assert_eq!(app.view().notice.as_ref().unwrap().1, "0:10.250");
    }
}
