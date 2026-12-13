use super::*;
use crate::playback::Loop;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Point(Duration),
    Range(Duration, Duration),
}

pub(super) fn available(state: &Snapshot) -> bool {
    state.seekable && state.duration.is_some_and(|d| !d.is_zero()) && state.state != State::Failed
}

pub(super) struct Dialog {
    anchor: Duration,
    duration: Duration,
    input: String,
    loop_only: bool,
}

impl Dialog {
    pub(super) fn new(state: &Snapshot, anchor: Duration) -> Option<Self> {
        available(state).then(|| Self {
            anchor,
            duration: state.duration.unwrap(),
            input: String::new(),
            loop_only: false,
        })
    }

    pub(super) fn edit_loop(&mut self, region: Loop) {
        self.loop_only = true;
        self.input = match region {
            Loop::Range(start, end) => format!("{} .. {}", timestamp(start), timestamp(end)),
            Loop::Start(start) => format!("{} .. ", timestamp(start)),
            Loop::Off => format!("{} .. ", timestamp(self.anchor)),
        };
    }

    fn target(&self) -> Result<Target, &'static str> {
        let input = self.input.trim();
        if let Some((a, b)) = input.split_once("..").or_else(|| input.split_once("-->")) {
            let start = self.time(a.trim(), self.anchor)?;
            if b.trim().is_empty() {
                return Err("Enter an end time or +duration");
            }
            let end = self.time(b.trim(), start)?;
            if end <= start {
                return Err("The end must be after the start");
            }
            return Ok(Target::Range(start, end));
        }
        if self.loop_only {
            return Err("Use start .. end or start .. +duration");
        }
        self.time(input, self.anchor).map(Target::Point)
    }

    fn time(&self, value: &str, anchor: Duration) -> Result<Duration, &'static str> {
        let outside = "Outside the duration of this file";
        let magnitude = value.strip_prefix(['+', '-']).unwrap_or(value);
        let delta = match magnitude.strip_suffix('%') {
            Some(percent) => {
                let invalid = "Enter a percentage from 0 to 100";
                let (whole, thousandths) = decimal_parts(percent)?;
                if whole.is_empty() || !whole.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(invalid);
                }
                let units = u128::from(whole.parse::<u8>().map_err(|_| invalid)?) * 1000
                    + u128::from(thousandths);
                if units > 100_000 {
                    return Err(invalid);
                }
                fraction(self.duration, units)
            }
            None => parse_time(magnitude)?,
        };
        let time = match value.as_bytes().first() {
            Some(b'+') => anchor.checked_add(delta),
            Some(b'-') => anchor.checked_sub(delta),
            _ => Some(delta),
        };
        time.filter(|t| *t <= self.duration).ok_or(outside)
    }
}

// Thousandths of one percent. Even Duration::MAX in nanos times 100_000 fits u128.
pub(super) fn fraction(duration: Duration, units: u128) -> Duration {
    let nanos = duration.as_nanos() * units / 100_000;
    Duration::new(
        (nanos / 1_000_000_000) as u64,
        (nanos % 1_000_000_000) as u32,
    )
}

// Split decimal seconds or percentages without floating-point rounding.
fn decimal_parts(input: &str) -> Result<(&str, u32), &'static str> {
    let (whole, fraction) = input
        .split_once(['.', ','])
        .map_or((input, None), |(s, f)| (s, Some(f)));
    let thousandths = if let Some(f) = fraction {
        if !(1..=3).contains(&f.len()) || !f.bytes().all(|b| b.is_ascii_digit()) {
            return Err("Use one to three digits after the decimal point");
        }
        f.parse::<u32>().map_err(|_| "Invalid decimal fraction")? * 10_u32.pow(3 - f.len() as u32)
    } else {
        0
    };
    Ok((whole, thousandths))
}

fn parse_time(input: &str) -> Result<Duration, &'static str> {
    let invalid = "Enter seconds, mm:ss or h:mm:ss";
    let (whole, millis) = decimal_parts(input)?;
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
        let title = if self.jump.as_ref().is_some_and(|dialog| dialog.loop_only) {
            "Edit A–B loop"
        } else {
            "Jump to time"
        };
        let response = modal(title, self.jump.is_some())
            .width(width)
            .show(ui, |ui| {
                let Some(dialog) = &mut self.jump else { return };
                text(title).font_size(18.).weight(600).show(ui);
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
                    .placeholder(if dialog.loop_only {
                        "1:20 .. +5"
                    } else {
                        "1:23.500, 37.5% or +30"
                    })
                    .show(ui)
                    .submitted();
                let target = dialog.target();
                let looping =
                    dialog.loop_only || dialog.input.contains("..") || dialog.input.contains("-->");
                if dialog.input.trim_end().ends_with("..")
                    || dialog.input.trim_end().ends_with("-->")
                {
                    text("Enter an end time or +duration, e.g. +5.500")
                        .font_size(13.)
                        .color(Color::Muted)
                        .show(ui);
                } else if dialog.input.trim().is_empty() {
                    text("Use + or - for offsets, or 1:20 .. +5 for a loop.")
                        .font_size(13.)
                        .color(Color::Muted)
                        .show(ui);
                } else {
                    match target {
                        Ok(Target::Range(a, b)) => {
                            fmt!("Loop {} – {}", timestamp(a), timestamp(b))
                                .font_size(13.)
                                .show(ui);
                        }
                        Ok(Target::Point(at)) => {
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
                        let clicked = button(if looping { "Set loop" } else { "Jump" })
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
            if let Some(target) = seek {
                let now = ui.now();
                match target {
                    Target::Point(position) => {
                        self.pending = Some(Action::Seek { position, now });
                        self.notify(now, timestamp(position));
                    }
                    Target::Range(a, b) => {
                        self.pending = Some(Action::Tool(VideoTool::LoopRange(a, b)));
                        self.notify(now, format!("Loop {} – {}", timestamp(a), timestamp(b)));
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
