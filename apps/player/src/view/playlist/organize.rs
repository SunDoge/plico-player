use super::*;
use std::collections::HashSet;

#[derive(Default)]
pub(super) struct Filter {
    pub query: String,
    // Built lazily and reused across keystrokes. Never index URL query strings.
    paths: Vec<String>,
    matches: Vec<usize>,
    dirty: bool,
}

impl Filter {
    pub fn invalidate(&mut self) {
        self.paths.clear();
        self.matches.clear();
        self.dirty = true;
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn results(&mut self, files: &[PathBuf], changed: bool) -> Option<&[usize]> {
        if self.query.trim().is_empty() {
            if changed {
                self.clear();
            }
            return None;
        }
        if self.dirty || changed {
            if self.paths.is_empty() {
                self.paths.extend(
                    files
                        .iter()
                        .map(|file| crate::media::display(file).to_string_lossy().to_lowercase()),
                );
            }
            let query = self.query.to_lowercase();
            let words = query.split_whitespace().collect::<Vec<_>>();
            self.matches.clear();
            self.matches.extend(
                self.paths.iter().enumerate().filter_map(|(i, path)| {
                    words.iter().all(|word| path.contains(word)).then_some(i)
                }),
            );
            self.dirty = false;
        }
        Some(&self.matches)
    }
}

#[derive(Clone, Copy)]
pub(in crate::view) enum Arrange {
    Name,
    Path,
    Reverse,
    Deduplicate,
}

impl Playlist {
    pub(in crate::view) fn arrange(&mut self, order: Arrange) {
        if self.files.len() < 2 {
            return;
        }
        // Permute indices first so the live decoder, history and queued next
        // item stay attached to their original occurrences, even for repeats.
        let mut indices = (0..self.files.len()).collect::<Vec<_>>();
        match order {
            Arrange::Name | Arrange::Path => {
                let keys = self
                    .files
                    .iter()
                    .map(|file| {
                        let path = crate::media::display(file);
                        let name = match order {
                            Arrange::Name => path.file_name().unwrap_or(path.as_os_str()),
                            _ => path.as_os_str(),
                        };
                        name.as_encoded_bytes()
                    })
                    .collect::<Vec<_>>();
                indices.sort_by(|&a, &b| files::natural(keys[a], keys[b]));
            }
            Arrange::Reverse => indices.reverse(),
            Arrange::Deduplicate => {
                // Compare original bytes. Signed URLs with the same visible
                // title can address different resources.
                let mut seen = HashSet::new();
                seen.insert(self.files[self.current].as_os_str());
                indices.retain(|&i| i == self.current || seen.insert(self.files[i].as_os_str()));
            }
        }
        let mut positions = vec![None; self.files.len()];
        let mut sorted = Vec::with_capacity(indices.len());
        for old in indices {
            positions[old] = Some(sorted.len());
            sorted.push(std::mem::take(&mut self.files[old]));
        }
        self.current = positions[self.current].unwrap();
        self.files = sorted;
        self.remap_entries(|i| positions[i]);
        self.filter.invalidate();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use plico_renderer::{FrameSource, GesturePhase, Point, UiEvent, WheelDeltaMode, WheelEvent};
    use plico_tree::{Size, TreeTester, widgets::ScrollAxis};

    #[test]
    fn sorting_preserves_selected_occurrence_and_shuffle_history() {
        let mut view = PlayerView::with_files(vec![
            "b/Episode 10.mp4".into(),
            "b/Episode 2.mp4".into(),
            "a/Episode 2.mp4".into(),
            "b/Episode 10.mp4".into(),
        ]);
        view.apply(Action::Shuffle);
        view.list.choose(3);
        view.edit_queue(2, Edit::Next);
        view.apply(Action::Arrange(Arrange::Name));
        assert_eq!(view.list.current, 3);
        assert_eq!(view.list.files[0], PathBuf::from("b/Episode 2.mp4"));
        view.apply(Action::Arrange(Arrange::Path));
        assert_eq!(view.list.files[0], PathBuf::from("a/Episode 2.mp4"));
        view.apply(Action::Arrange(Arrange::Reverse));
        assert_eq!(view.list.current, 0);
        assert_eq!(view.list.step(false), Some(1));
        assert_eq!(view.list.step(true), Some(0));
        view.apply(Action::Arrange(Arrange::Deduplicate));
        assert_eq!(view.list.files.len(), 3);
        assert_eq!(view.list.step(false), None);
        assert_eq!(view.list.step(true), Some(2));
        assert_eq!(view.list.files[2], PathBuf::from("a/Episode 2.mp4"));
        assert_eq!(view.list.step(true), Some(1));
        assert_eq!(view.list.step(true), None);
    }

    #[test]
    fn filter_refreshes_after_queue_edits_and_never_indexes_url_secrets() {
        let mut view = PlayerView::with_files(vec![
            "https://a.example/audio?token=secret".into(),
            "https://a.example/audio?token=other".into(),
            "Season/第2集.mp4".into(),
            "Season/第2集.mp4".into(),
        ]);
        let list = &mut view.list;
        list.filter.query = "secret".into();
        assert!(list.filter.results(&list.files, true).unwrap().is_empty());
        list.filter.query = "第2 SEASON".into();
        assert_eq!(list.filter.results(&list.files, true).unwrap(), &[2, 3]);
        list.choose(3);
        list.arrange(Arrange::Deduplicate);
        assert_eq!(list.current, 2);
        assert_eq!(list.filter.results(&list.files, false).unwrap(), &[2]);
        list.append(vec!["Season/第20集.mp4".into()]);
        assert_eq!(list.filter.results(&list.files, false).unwrap(), &[2, 3]);
        view.edit_queue(0, Edit::Remove);
        let list = &mut view.list;
        assert_eq!(list.filter.results(&list.files, false).unwrap(), &[1, 2]);
        list.replace(vec!["new.mp4".into()]);
        assert!(list.filter.results(&list.files, false).is_none());
    }

    struct Harness(Playlist, Option<Action>);

    impl TreeView for Harness {
        #[component]
        fn show(&mut self, ui: &mut Ui<'_>) {
            if let Some(action) = self.0.panel(ui, 272.) {
                self.1 = Some(action);
            }
        }
    }

    #[test]
    fn browsing_a_large_queue_survives_redraws_and_filtered_enter_uses_original_index() {
        let mut list = Playlist::default();
        list.replace(
            (0..50_000)
                .map(|i| format!("Film {i}.mp4").into())
                .collect(),
        );
        let mut app = TreeTester::with_viewport(Harness(list, None), Size::new(272., 510.));
        app.frame();
        let axis = ScrollAxis::Vertical;
        let bounds = app.scroll_viewports(axis)[0].0;
        assert!(
            app.source
                .handle_event(UiEvent::Wheel(WheelEvent {
                    position: Point {
                        x: 50.,
                        y: bounds.y0 + 50.
                    },
                    delta_x: 0.,
                    delta_y: 4_000.,
                    delta_mode: WheelDeltaMode::Pixel,
                    phase: GesturePhase::Changed,
                    modifiers: Modifiers::empty(),
                }))
                .handled
        );
        for _ in 0..5 {
            app.source.request_rebuild();
            app.advance(Duration::from_millis(80));
        }
        assert!(
            app.scroll_offsets(axis)[0] > 1500.,
            "{:?}",
            app.scroll_offsets(axis)
        );
        app.click("Show current item");
        assert_eq!(app.scroll_offsets(axis)[0], 0.);
        app.click("Search playlist");
        app.type_text("49999");
        assert!(app.has_text("50000   Film 49999.mp4"));
        app.press_key("Enter");
        assert!(matches!(app.view().1, Some(Action::Select(49999))));
        app.click("Clear search");
        assert!(app.has_text("1   Film 0.mp4"));
        app.type_text("Film 497");
        app.press_key("ArrowDown");
        app.press_key("Enter");
        assert!(matches!(app.view().1, Some(Action::Select(1497))));
        app.press_key("Escape");
        assert!(app.view().0.filter.query.is_empty());
    }
}
