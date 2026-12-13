//! Network access and exporting potentially signed URLs require explicit consent.
//! Keep the exact expanded entries until confirmation; never reread a changed list.
use super::*;

pub(in crate::view) enum Operation {
    Import { append: bool },
    Export(PathBuf),
}

pub(in crate::view) struct Review {
    operation: Operation,
    batch: Batch,
    links: usize,
    origins: String,
}

impl PlayerView {
    pub(in crate::view) fn review_list(&mut self, batch: Batch, operation: Operation) {
        let mut links = 0;
        let mut origins = Vec::new();
        // Canonical HTTP(S) URLs have no credentials. Keep a bounded preview,
        // excluding paths, signed parameters and fragments.
        for path in &batch.files {
            if crate::media::is_url(path) {
                links += 1;
                if origins.len() < 4
                    && let Some(raw) = path.to_str()
                    && let Some(origin) = raw.split('/').nth(2)
                    && !origins.contains(&origin)
                {
                    origins.push(origin);
                }
            }
        }
        if origins.len() == 4 {
            origins[3] = "…";
        }
        self.list_review = Some(Review {
            operation,
            origins: origins.join(", "),
            batch,
            links,
        });
        if links == 0 {
            self.resolve_list(true);
        }
    }

    pub(in crate::view) fn resolve_list(&mut self, accept: bool) {
        let Some(review) = self.list_review.take() else {
            return;
        };
        if !accept {
            return;
        }
        match review.operation {
            Operation::Import { append } => self.install_files(review.batch, append),
            Operation::Export(path) => {
                self.queue_job(jobs::Job::Export(path, Box::new(review.batch)))
            }
        }
    }

    #[component]
    pub(in crate::view) fn list_review_dialog(&mut self, ui: &mut Ui<'_>) {
        let mut decision = None;
        let response = modal("Playlist links", self.list_review.is_some())
            .width((ui.viewport_width() - 32.).clamp(200., 440.))
            .show(ui, |ui| {
                let Some(review) = &self.list_review else {
                    return;
                };
                let (title, detail, label) = match review.operation {
                    Operation::Import { append } => (
                        "Allow online media?",
                        "Playback can connect to remote servers or your local network. Only continue if you trust this playlist.",
                        if append { "Add playlist" } else { "Open playlist" },
                    ),
                    Operation::Export(_) => (
                        "Save full links?",
                        "Links are saved as plain text. Anyone with the file may be able to use private access tokens in these links.",
                        "Save links",
                    ),
                };
                text(title).font_size(18.).weight(600).show(ui);
                fmt!("Online entries: {} of {}", review.links, review.batch.files.len())
                    .color(Color::Muted)
                    .show(ui);
                text(&review.origins).ellipsis(true).show(ui);
                text(detail).wrap(true).show(ui);
                row().width_full().gap(8.).justify(Justify::End).show(ui, |ui| {
                    if button("Cancel").ghost().show(ui).clicked() {
                        decision = Some(false);
                    }
                    if button(label).primary().show(ui).clicked() {
                        decision = Some(true);
                    }
                });
            });
        if response.dismissed() {
            decision = Some(false);
        }
        if let Some(accept) = decision {
            self.pending = Some(Action::ReviewList(accept));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use plico_tree::TreeTester;
    use std::{fs, time::Instant};

    fn finish(view: &mut PlayerView) {
        let start = Instant::now();
        while view.queue_task.is_some() {
            view.poll_playlist();
            assert!(start.elapsed() < Duration::from_secs(4));
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(view.load_error.is_none(), "{:?}", view.load_error);
    }

    #[test]
    fn mixed_list_review_preserves_queue_on_cancel_and_saves_exact_links() {
        let dir = tempfile::tempdir().unwrap();
        let local = dir.path().join("movie.mp4");
        let list = dir.path().join("mix.m3u8");
        let saved = dir.path().join("saved.m3u");
        let url = "https://example.test/live.m3u8?a=secret&b=2";
        fs::write(&local, []).unwrap();
        fs::write(&list, format!("#EXTM3U\n{url}\nmovie.mp4\n{url}\n")).unwrap();
        let mut player = PlayerView::default();
        player.list.append(vec![local.clone()]);
        player.accept_files(vec![list.clone()], true);
        finish(&mut player);
        let mut app = TreeTester::new(player);
        assert!(app.has_text("Online entries: 2 of 3"));
        assert!(app.has_text("example.test"));
        assert!(!app.has_text(url));
        app.press_key("Escape");
        assert!(app.view().list_review.is_none());
        assert_eq!(app.view().list.files, std::slice::from_ref(&local));
        app.view_mut().accept_files(vec![list.clone()], true);
        finish(app.view_mut());
        fs::write(&list, "https://changed.test/").unwrap();
        app.resize(800, 500);
        app.frame();
        app.click("Add playlist");
        let expected = vec![local.clone(), url.into(), local, url.into()];
        assert_eq!(app.view().list.files, expected);
        assert_eq!(app.view().list.current, 0);
        assert!(app.view().playback.is_none());

        fs::write(&saved, "original").unwrap();
        for accept in [false, true] {
            app.view_mut()
                .review_list(expected.clone().into(), Operation::Export(saved.clone()));
            app.resize(if accept { 801 } else { 802 }, 500);
            app.frame();
            assert!(app.has_text("Save full links?"));
            app.click(if accept { "Save links" } else { "Cancel" });
            finish(app.view_mut());
            if accept {
                assert_eq!(files::expand(vec![saved.clone()]).unwrap().files, expected);
                assert_eq!(
                    fs::read_to_string(&saved).unwrap(),
                    format!("#EXTM3U\nmovie.mp4\n{url}\nmovie.mp4\n{url}\n")
                );
            } else {
                assert_eq!(fs::read_to_string(&saved).unwrap(), "original");
            }
        }
    }
}
