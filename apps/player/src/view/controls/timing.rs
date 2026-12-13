use super::*;

#[derive(Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum ClockMode {
    #[default]
    Total,
    Remaining,
    Watch,
}

impl ClockMode {
    pub(crate) const OPTIONS: [(Self, &'static str); 3] = [
        (Self::Total, "Total duration"),
        (Self::Remaining, "Remaining media time"),
        (Self::Watch, "Remaining watch time"),
    ];

    fn next(self) -> Self {
        match self {
            Self::Total => Self::Remaining,
            Self::Remaining => Self::Watch,
            Self::Watch => Self::Total,
        }
    }

    fn readout(self, duration: Duration, position: Duration, speed: Speed) -> String {
        let remaining = duration.saturating_sub(position);
        // Round up countdowns so the final partial second never reads zero.
        let countdown = |factor: f64| {
            clock_text(Duration::from_secs(
                (remaining.as_secs_f64() / factor).ceil() as u64,
            ))
        };
        match self {
            Self::Total => clock_text(duration),
            Self::Remaining => format!("−{}", countdown(1.)),
            Self::Watch => format!("≈{}", countdown(speed.factor())),
        }
    }
}

impl PlayerView {
    #[component]
    pub(super) fn timing(&mut self, ui: &mut Ui<'_>, state: &Snapshot) {
        let position = self.timeline_position(state);
        let elapsed = clock_text(position);
        let mode = self.settings.clock_mode;
        let duration = state.duration.filter(|d| !d.is_zero());
        let value =
            duration.map_or_else(|| "–:––".into(), |d| mode.readout(d, position, state.speed));
        let stamp = format!("{elapsed} / {value}");
        if button_base(format!("Jump to time, {stamp}"))
            .align(Align::Center)
            .ghost()
            .height(32.)
            .min_width(0.)
            .padding_x(4.)
            .tooltip(format!("Jump to time…   {stamp}"))
            .disabled(!jump::available(state))
            .show_children(ui, |ui| {
                text(elapsed).font_size(13.).ellipsis(true).show(ui);
            })
            .clicked()
        {
            self.pending = Some(Action::Jump);
        }
        if ui.viewport_width() < 470. {
            return;
        }
        text("/").color(Color::Muted).font_size(13.).show(ui);
        let next = match mode {
            ClockMode::Total => "Show remaining media time".to_owned(),
            ClockMode::Remaining => format!("Show watch time at {}", state.speed.label()),
            ClockMode::Watch => "Show total duration".to_owned(),
        };
        if button_base(format!("{next}, {value}"))
            .align(Align::Center)
            .ghost()
            .height(32.)
            .min_width(0.)
            .padding_x(4.)
            .tooltip(next)
            .disabled(duration.is_none())
            .show_children(ui, |ui| {
                text(value).font_size(13.).ellipsis(true).show(ui);
            })
            .clicked()
        {
            self.pending = Some(Action::Settings(settings::Settings {
                clock_mode: mode.next(),
                ..self.settings
            }));
        }
    }
}
