use super::*;

#[derive(Default, Clone, Copy)]
pub(super) enum Calibration {
    #[default]
    Off,
    First,
    Second(Mark),
}

impl Calibration {
    #[component]
    pub(super) fn controls(&mut self, ui: &mut Ui<'_>, timing: Timing) {
        row()
            .width_full()
            .gap(4.)
            .align(Align::Center)
            .show(ui, |ui| {
                let (label, hint, next) = match *self {
                    Self::Off => (
                        "Fix drift",
                        format!("Time scale {:.3}%", timing.percentage()),
                        Self::First,
                    ),
                    Self::First => ("Cancel", "Mark a line as you hear it.".into(), Self::Off),
                    Self::Second(first) => (
                        "Cancel",
                        format!("A at {}. Mark another line.", jump::timestamp(first.media)),
                        Self::Off,
                    ),
                };
                text(hint).grow(1.).wrap(true).color(Color::Muted).show(ui);
                if button(label).ghost().show(ui).clicked() {
                    *self = next;
                    ui.request_rebuild();
                }
            });
    }

    #[component]
    pub(super) fn align_button(
        &mut self,
        ui: &mut Ui<'_>,
        timing: Timing,
        mark: Mark,
    ) -> Option<Timing> {
        let (label, result, help) = match *self {
            Self::Off => (
                "Sync",
                timing.align(mark),
                "Align this line with the current playback time",
            ),
            Self::First => (
                "Set A",
                Some(timing),
                "Mark this line at the current playback time",
            ),
            Self::Second(first) => (
                "Set B",
                Timing::fit(first, mark),
                "Apply the timing of both marked lines",
            ),
        };
        let help = match (*self, result) {
            (Self::Off, None) => "Select a line within 60 seconds of its expected time",
            (_, None) => {
                "Pick two lines at least one second apart in the same order, with 50–200% timing and ±60 s offset"
            }
            _ => help,
        };
        if !button(label)
            .ghost()
            .padding_x(6.)
            .tooltip(help)
            .disabled(result.is_none())
            .show(ui)
            .clicked()
        {
            return None;
        }
        ui.request_rebuild();
        if matches!(*self, Self::First) {
            *self = Self::Second(mark);
            None
        } else {
            *self = Self::Off;
            result
        }
    }
}
