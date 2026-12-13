use super::*;

impl PlayerView {
    pub(super) fn retry_playback(&mut self) -> bool {
        let Some(restore) = self.playback.as_ref().and_then(Playback::retry_point) else {
            return false;
        };
        let Some(path) = self.path.clone() else {
            return false;
        };
        let (position, playing) = restore.transport;
        self.open_session(path, Some(position), playing, restore.settings);
        true
    }

    #[component]
    pub(super) fn stream_actions(ui: &mut Ui<'_>, pending: &mut Option<Action>, retry: bool) {
        row().gap(8.).align(Align::Center).show(ui, |ui| {
            if retry && button("Retry").primary().show(ui).clicked() {
                *pending = Some(Action::RetryPlayback);
            }
            if button("Cancel").show(ui).clicked() {
                *pending = Some(Action::CancelStream);
            }
        });
    }

    #[component]
    pub(super) fn buffering(&mut self, ui: &mut Ui<'_>) {
        column()
            .absolute(0., 0.)
            .size_full()
            .align(Align::Center)
            .justify(Justify::Center)
            .show(ui, |ui| {
                column()
                    .background(Color::Surface)
                    .radius(12.)
                    .padding(12.)
                    .align(Align::Center)
                    .gap(8.)
                    .show(ui, |ui| {
                        row().gap(8.).align(Align::Center).show(ui, |ui| {
                            spinner(ui, 18.);
                            text("Buffering…").show(ui);
                        });
                        Self::stream_actions(ui, &mut self.pending, true);
                    });
            });
    }
}

#[cfg(test)]
pub(super) mod tests;
