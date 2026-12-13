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

    pub fn results(
        &mut self,
        files: &[PathBuf],
        web: &BTreeMap<usize, WebEntry>,
        changed: bool,
    ) -> Option<&[usize]> {
        if self.query.trim().is_empty() {
            if changed {
                self.clear();
            }
            return None;
        }
        if self.dirty || changed {
            if self.paths.is_empty() {
                self.paths.extend(files.iter().enumerate().map(|(i, file)| {
                    let path = crate::media::display(file).to_string_lossy();
                    if let Some(title) = web.get(&i).and_then(|entry| entry.title.as_ref()) {
                        format!("{title} {path}").to_lowercase()
                    } else {
                        path.to_lowercase()
                    }
                }));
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
        self.reorder(indices);
    }

    // Return the old current item's new index, or None if it was removed.
    pub(super) fn reorder(&mut self, indices: Vec<usize>) -> Option<usize> {
        let mut positions = vec![None; self.files.len()];
        let mut sorted = Vec::with_capacity(indices.len());
        for old in indices {
            positions[old] = Some(sorted.len());
            sorted.push(std::mem::take(&mut self.files[old]));
        }
        let current = positions[self.current];
        self.current = current.unwrap_or_default();
        self.files = sorted;
        self.remap_entries(|i| positions[i]);
        self.filter.invalidate();
        current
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
        assert!(
            list.filter
                .results(&list.files, &list.web, true)
                .unwrap()
                .is_empty()
        );
        list.filter.query = "第2 SEASON".into();
        assert_eq!(
            list.filter.results(&list.files, &list.web, true).unwrap(),
            &[2, 3]
        );
        list.choose(3);
        list.arrange(Arrange::Deduplicate);
        assert_eq!(list.current, 2);
        assert_eq!(
            list.filter.results(&list.files, &list.web, false).unwrap(),
            &[2]
        );
        list.append(vec!["Season/第20集.mp4".into()]);
        assert_eq!(
            list.filter.results(&list.files, &list.web, false).unwrap(),
            &[2, 3]
        );
        view.edit_queue(0, Edit::Remove);
        let list = &mut view.list;
        assert_eq!(
            list.filter.results(&list.files, &list.web, false).unwrap(),
            &[1, 2]
        );
        list.replace(vec!["new.mp4".into()]);
        assert!(list.filter.results(&list.files, &list.web, false).is_none());
    }

    struct Harness(Playlist, Option<Action>);

    #[test]
    fn bulk_filtered_selection_never_starts_playback() {
        let mut list = Playlist::default();
        list.replace(vec!["A1.mp4".into(), "B.mp4".into(), "A2.mp4".into()]);
        let mut app = TreeTester::with_viewport(Harness(list, None), Size::new(272., 510.));
        app.frame();
        app.click("Select");
        app.click("B.mp4");
        assert!(app.has_text("1 selected"));
        app.click("Select item 2");
        assert!(app.has_text("0 selected"));
        app.click("Select item 2");
        assert!(app.has_text("1 selected"));
        app.click("Search playlist");
        app.type_text("A");
        assert!(app.has_text("0 selected"));
        app.press_key("Enter");
        assert_eq!(app.view().0.selection, Some([0].into()));
        app.click("All");
        assert_eq!(app.view().0.selection, Some([0, 2].into()));
        app.click("None");
        assert!(app.has_text("0 selected"));
        app.click("Done");
        assert!(app.view().0.selection.is_none());
        assert!(app.view().1.is_none());
        app.click("A2.mp4");
        assert!(matches!(app.view().1, Some(Action::Select(2))));
    }

    #[test]
    fn bulk_order_tracks_duplicate_occurrences_and_shuffled_next() {
        let mut view = PlayerView::default();
        view.list.replace(vec!["same.mp4".into(); 5]);
        view.list.choose(2);
        for i in 0..5 {
            view.list.audio.insert(
                i,
                Soundtracks {
                    delay_ms: i as i32,
                    ..Default::default()
                },
            );
        }
        let sub = Attachment::primary("caption.srt".into());
        view.list.remember_subtitles(vec![sub.clone()]);
        for (op, indices, order) in [
            (Bulk::Top, vec![1, 3], vec![1, 3, 0, 2, 4]),
            (Bulk::Bottom, vec![0, 1], vec![0, 2, 4, 1, 3]),
            (Bulk::Next, vec![0, 1, 4], vec![2, 0, 3, 4, 1]),
            (Bulk::Keep, vec![0, 2, 4], vec![2, 3, 1]),
            (Bulk::Remove, vec![1, 2], vec![2]),
        ] {
            view.list.selection = Some(indices.into_iter().collect());
            view.apply(Action::Bulk(op));
            assert_eq!(
                view.list
                    .audio
                    .values()
                    .map(|s| s.delay_ms)
                    .collect::<Vec<_>>(),
                order
            );
            assert_eq!(view.list.current_subtitles(), std::slice::from_ref(&sub));
            assert!(view.list.selection.is_none());
        }
        view.list.append(vec!["same.mp4".into(); 4]);
        view.list.toggle_shuffle();
        view.list.selection = Some([0, 2, 4].into());
        view.apply(Action::Bulk(Bulk::Next));
        assert_eq!(view.list.step(true), Some(2));
        assert_eq!(view.list.step(true), Some(4));
        assert_eq!(view.list.step(false), Some(2));
    }

    impl TreeView for Harness {
        #[component]
        fn show(&mut self, ui: &mut Ui<'_>) {
            if let Some(action) = self
                .0
                .panel(ui, 272., Duration::ZERO, &Default::default(), true)
            {
                self.1 = Some(action);
            }
        }
    }

    use plico_renderer::{PointerButton, PointerEvent, PointerPhase, PointerProperties};
    fn pointer(app: &mut TreeTester<Harness>, phase: PointerPhase, x: f64, y: f64) {
        let event = PointerEvent {
            phase,
            position: Point { x, y },
            button: Some(PointerButton::Primary),
            buttons: u32::from(phase != PointerPhase::Up),
            modifiers: Modifiers::empty(),
            properties: PointerProperties::default(),
        };
        app.source.dispatch(&mut app.text, UiEvent::Pointer(event));
        app.frame();
    }

    #[test]
    fn long_file_name_leaves_duration_inside_the_row() {
        let mut list = Playlist::default();
        let name = "very long episode title ".repeat(9) + ".mp4";
        list.replace(vec![name.clone().into(), "next.mp4".into()]);
        list.observe_duration(Duration::from_secs(3795));
        let mut app = TreeTester::with_viewport(Harness(list, None), Size::new(272., 510.));
        app.frame();
        let time = app.text_bounds("1:03:15").unwrap();
        let [x, _, width, _] = app.find(&name).unwrap().bounds.map(f64::from);
        assert!(
            time.width() > 32. && time.x0 >= x && time.x1 <= x + width,
            "{time:?} vs {x} + {width}"
        );
    }

    #[test]
    fn edge_scroll_keeps_pointer_capture_across_virtual_windows() {
        let mut list = Playlist::default();
        list.replace((0..40).map(|i| format!("Film {i}.mp4").into()).collect());
        let mut app = TreeTester::with_viewport(Harness(list, None), Size::new(272., 510.));
        app.frame();
        let axis = ScrollAxis::Vertical;
        let bounds = app.scroll_viewports(axis)[0].0;
        let [left, ..] = app.find("Film 0.mp4").unwrap().bounds.map(f64::from);
        let grip = left - 14.;
        // Holding the grip still near the bottom must not move the list.
        let last = (bounds.height() / 44.).floor() * 44. + bounds.y0;
        let down = if bounds.y1 - last > 10. {
            bounds.y1 - 6.
        } else {
            last - 8.
        };
        pointer(&mut app, PointerPhase::Down, grip, down);
        for _ in 0..4 {
            app.advance(Duration::from_millis(32));
        }
        assert_eq!(app.scroll_offsets(axis)[0], 0.);
        pointer(&mut app, PointerPhase::Up, grip, down);
        assert!(app.view().1.is_none());
        let [x, top, _, bottom] = app.find("Film 1.mp4").unwrap().bounds.map(f64::from);
        pointer(&mut app, PointerPhase::Down, x - 14., (top + bottom) / 2.);
        let edge = bounds.y1 - 1.;
        pointer(&mut app, PointerPhase::Move, x, edge);
        for _ in 0..30 {
            app.advance(Duration::from_millis(32));
        }
        let offset = app.scroll_offsets(axis)[0];
        assert!(offset > 600., "offset {offset}");
        assert!(!app.has_text("6   Film 5.mp4"));
        pointer(&mut app, PointerPhase::Move, x, bounds.center().y);
        app.advance(Duration::from_millis(100));
        assert_eq!(app.scroll_offsets(axis)[0], offset);
        pointer(&mut app, PointerPhase::Move, x, bounds.y0 + 1.);
        for _ in 0..6 {
            app.advance(Duration::from_millis(32));
        }
        assert!(app.scroll_offsets(axis)[0] < offset - 100.);
        pointer(&mut app, PointerPhase::Move, x, edge);
        assert!(app.settle_for(120, Duration::from_millis(32)));
        pointer(&mut app, PointerPhase::Up, x, edge);
        assert!(matches!(
            app.view().1,
            Some(Action::Edit(1, Edit::MoveTo(39)))
        ));
    }

    #[test]
    fn dragging_the_grip_reorders_without_selecting_or_losing_track_identity() {
        let mut view = PlayerView::with_files(vec![
            "same.mp4".into(),
            "second.mp4".into(),
            "same.mp4".into(),
            "last.mp4".into(),
        ]);
        view.apply(Action::Shuffle);
        view.list.choose(2);
        view.list
            .subtitles
            .insert(2, vec![Attachment::primary("alt.srt".into())]);
        let mut app = TreeTester::with_viewport(
            Harness(std::mem::take(&mut view.list), None),
            Size::new(272., 510.),
        );
        app.frame();
        let [left, top, _, bottom] = app.find("second.mp4").unwrap().bounds.map(f64::from);
        let y = (top + bottom) * 0.5;
        let grip = left - 14.;
        for cancel in [true, false] {
            pointer(&mut app, PointerPhase::Down, grip, y + 44.);
            pointer(&mut app, PointerPhase::Move, left + 8., y - 54.);
            if cancel {
                app.press_key("Escape");
            }
            pointer(&mut app, PointerPhase::Up, left + 8., y - 54.);
            if cancel {
                assert!(app.view().1.is_none());
            }
        }
        let Some(Action::Edit(2, edit @ Edit::MoveTo(0))) = app.view_mut().1.take() else {
            panic!("expected insertion before the first item, grip={grip}, middle={y}");
        };
        pointer(&mut app, PointerPhase::Down, grip, y - 44.);
        pointer(&mut app, PointerPhase::Move, left + 8., y + 54.);
        pointer(&mut app, PointerPhase::Up, left + 8., y + 54.);
        assert!(matches!(
            app.view().1,
            Some(Action::Edit(0, Edit::MoveTo(2)))
        ));
        view.list = std::mem::take(&mut app.view_mut().0);
        view.edit_queue(2, edit);
        assert_eq!(view.list.current, 0);
        assert_eq!(
            view.list.current_subtitles(),
            &[Attachment::primary("alt.srt".into())]
        );
        assert_eq!(view.list.step(false), Some(1));
        assert_eq!(view.list.step(true), Some(0));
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
