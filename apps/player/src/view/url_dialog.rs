use super::*;
impl PlayerView {
    #[component]
    pub(super) fn url_dialog(&mut self, ui: &mut Ui<'_>) {
        let mut close = false;
        let mut open = None;
        let mut append = false;
        let response = modal("Open URL", self.url.is_some())
            .width((ui.viewport_width() - 32.).clamp(200., 520.))
            .show(ui, |ui| {
                let Some(input) = self.url.as_mut() else {
                    return;
                };
                text("Open URL").font_size(18.).weight(600).show(ui);
                let submit = text_input("Media URL", input)
                    .width_full()
                    .placeholder("https://example.org/video.mp4")
                    .show(ui)
                    .submitted();
                let target = crate::media::parse(input);
                if !input.is_empty()
                    && let Err(message) = target
                {
                    text(message).color(Color::Danger).wrap(true).show(ui);
                } else {
                    text("Stream a direct media link. URLs are excluded from Recent.")
                        .font_size(13.)
                        .color(Color::Muted)
                        .wrap(true)
                        .show(ui);
                }
                row()
                    .width_full()
                    .gap(8.)
                    .justify(Justify::End)
                    .show(ui, |ui| {
                        close = button("Cancel").ghost().show(ui).clicked();
                        if !self.list.files.is_empty() {
                            append = button("Add to playlist")
                                .disabled(target.is_err())
                                .show(ui)
                                .clicked();
                        }
                        let clicked = button("Open")
                            .primary()
                            .disabled(target.is_err())
                            .show(ui)
                            .clicked();
                        if submit || clicked || append {
                            open = target.ok();
                        }
                    });
            });
        if response.dismissed() || close || open.is_some() {
            self.url = None;
            ui.request_rebuild();
            if let Some(path) = open {
                self.pending = Some(if append {
                    Action::AppendUrl(path)
                } else {
                    Action::Open(vec![path])
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use plico_tree::TreeTester;

    #[test]
    fn rejects_file_urls_and_closes_without_replacing_the_queue() {
        let mut app = TreeTester::new(PlayerView::default());
        app.view_mut().apply(Action::Url);
        app.frame();
        app.type_text("file:///tmp/local.mp4");
        app.press_key("Enter");
        assert!(app.has_text("Enter an HTTP or HTTPS media URL"));
        assert!(app.view().url.is_some());
        app.press_key("Escape");
        assert!(app.view().url.is_none());
        assert!(app.view().playback.is_none());
    }
}

#[test]
fn append_url_preserves_current_item() {
    let mut view = PlayerView::default();
    view.list.append(vec!["one.mp4".into(), "two.mp4".into()]);
    view.list.current = 1;
    view.apply(Action::Url);
    let mut app = plico_tree::TreeTester::new(view);
    app.type_text("https://example.test/audio?token=1");
    app.click("Add to playlist");
    assert_eq!(app.view().list.files.len(), 3);
    assert_eq!(app.view().list.current, 1);
    assert!(app.view().playback.is_none());
    assert!(app.view().url.is_none());
}
