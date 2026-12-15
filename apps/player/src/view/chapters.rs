use super::*;

/// Avoid expanding an entire audiobook into a context menu or select on each frame.
pub(super) const COMPACT_LIMIT: usize = 24;

#[derive(Default)]
struct Browser {
    query: String,
    count: Option<usize>,
    filtered: Option<Vec<usize>>,
    cursor: usize,
}

#[component]
pub(super) fn panel(ui: &mut Ui<'_>, state: &Snapshot, width: f32) -> Option<Action> {
    let mut action = None;
    sidebar::list_panel(width).gap(6.).show(ui, |ui| {
        ui.local(Browser::default, |browser, ui| {
            let chapters = &state.tracks.chapters;
            let current = state.tracks.chapter_at(state.position);
            let initial = browser.count.replace(chapters.len()) != Some(chapters.len());
            let mut locate = false;
            row().width_full().align(Align::Center).show(ui, |ui| {
                text("Chapters").weight(600).grow(1.).show(ui);
                if button("Current")
                    .ghost()
                    .disabled(current.is_none())
                    .show(ui)
                    .clicked()
                {
                    browser.query.clear();
                    locate = true;
                }
                if controls::icon_button("Close chapters", &crate::icons::X)
                    .show(ui)
                    .clicked()
                {
                    action = Some(Action::Panel(Panel::Chapters));
                }
            });
            if chapters.is_empty() {
                text("No chapters").color(Color::Muted).show(ui);
                return;
            }
            let input = search_field("Search chapters", &mut browser.query)
                .placeholder("Title or timestamp")
                .request_focus(initial)
                .show(ui);
            if !input.changed() && input.navigation() == Some(InputNavigation::Cancel) {
                action = Some(Action::Panel(Panel::Chapters));
            }
            let reset = initial || input.changed() || locate;
            if reset {
                let query = browser.query.trim().to_lowercase();
                browser.filtered = (!query.is_empty()).then(|| {
                    chapters
                        .iter()
                        .enumerate()
                        .filter_map(|(i, ch)| {
                            let title = ch.title.to_lowercase();
                            // A number in a title (e.g. "Part 2") should not
                            // also match every timestamp containing that digit.
                            query
                                .split_whitespace()
                                .all(|word| {
                                    title.contains(word)
                                        || (word.contains(':')
                                            && jump::timestamp(ch.start).contains(word))
                                })
                                .then_some(i)
                        })
                        .collect()
                });
                browser.cursor = if browser.filtered.is_some() {
                    0
                } else {
                    current.unwrap_or(0)
                };
                ui.request_rebuild();
            }
            let rows = browser.filtered.as_deref();
            let count = rows.map_or(chapters.len(), <[usize]>::len);
            if count == 0 {
                text("No matching chapters").color(Color::Muted).show(ui);
                return;
            }
            let (cursor, moved) = search::navigate(browser.cursor, count, input.navigation());
            browser.cursor = cursor;
            let index = |row: usize| rows.map_or(row, |ids| ids[row]);
            let seek = |i: usize, now| Action::Seek {
                position: chapters[i].start,
                now,
            };
            if input.submitted() && state.seekable {
                action = Some(seek(index(cursor), ui.now()));
            }
            let reveal = (reset || moved).then_some(cursor);
            each(0..count)
                .item_height(58.)
                .standalone()
                .reveal(reveal)
                .show(ui, |ui, row_index| {
                    let i = index(row_index);
                    let chapter = &chapters[i];
                    let active = current == Some(i);
                    row()
                        .key(i)
                        .size_full()
                        .padding(sidebar::FOCUS_SPACE)
                        .align(Align::Center)
                        .gap(6.)
                        .show(ui, |ui| {
                            let mut item = button_base(&chapter.title)
                                .ghost()
                                .width(0.)
                                .min_width(0.)
                                .grow(1.)
                                .height_full()
                                .radius(8.)
                                .tooltip(chapter.title.as_str())
                                .disabled(!state.seekable);
                            if active {
                                item = item.background(Color::ControlPressed);
                            }
                            if input.focused && cursor == row_index {
                                item = item.border(1., Color::Focus);
                            }
                            if item
                                .show_children(ui, |ui| {
                                    column().width_full().gap(2.).show(ui, |ui| {
                                        fmt!(
                                            "{}   {}",
                                            if active { "Current" } else { "Chapter" },
                                            i + 1
                                        )
                                        .font_size(12.)
                                        .color(Color::Muted)
                                        .show(ui);
                                        fmt!("{}   {}", clock_text(chapter.start), chapter.title)
                                            .ellipsis(true)
                                            .show(ui);
                                    });
                                })
                                .clicked()
                            {
                                action = Some(seek(i, ui.now()));
                            }
                            let range = state.tracks.chapter_range(i, state.duration);
                            if let Some(clicked) = controls::loop_button(
                                ui,
                                controls::loop_tool(state, range),
                                ["Loop chapter", "Clear chapter loop"],
                            ) {
                                action = Some(clicked);
                            }
                        });
                });
        });
    });
    action
}

#[cfg(test)]
mod tests {
    use super::*;
    use plico_tree::{Size, TreeTester};
    use std::sync::Arc;

    #[derive(Default)]
    struct Harness(Snapshot, Option<Action>);
    impl TreeView for Harness {
        #[component]
        fn show(&mut self, ui: &mut Ui<'_>) {
            if let Some(action) = panel(ui, &self.0, 272.) {
                self.1 = Some(action);
            }
        }
    }

    #[test]
    fn current_chapter_and_filtered_seeks_keep_original_positions() {
        let mut h = Harness::default();
        h.0.seekable = true;
        h.0.position = Duration::from_secs(995);
        Arc::make_mut(&mut h.0.tracks).chapters = (0..1000)
            .map(|i| crate::ffmpeg::Chapter {
                start: Duration::from_millis(i * 1000 + 123),
                end: None,
                title: format!("Scene {i}"),
            })
            .collect();
        let mut app = TreeTester::with_viewport(h, Size::new(272., 500.));
        app.frame();
        assert!(app.has_text("Current   995"));
        assert!(!app.has_text("Chapter   1"));
        app.type_text("SCENE 48");
        app.press_key("ArrowDown");
        app.press_key("Enter");
        assert!(
            matches!(app.view().1,Some(Action::Seek{position,..}) if position==Duration::from_millis(148123))
        );
        app.press_key("Escape");
        app.type_text("16:39.123");
        app.press_key("Enter");
        assert!(
            matches!(app.view().1,Some(Action::Seek{position,..}) if position==Duration::from_millis(999123))
        );
        app.click("Current");
        assert!(app.has_text("Current   995"));
        app.click("Search chapters");
        app.type_text("missing");
        assert!(app.has_text("No matching chapters"));
        app.press_key("Escape");
        app.press_key("Escape");
        assert!(matches!(app.view().1, Some(Action::Panel(Panel::Chapters))));
    }

    #[test]
    #[ignore = "tools/test-tracks.sh creates chapters with a 500 ms gap"]
    fn media_tracks_chapter_loop_wraps_before_gap_and_preserves_pause() {
        use crate::playback::Loop;
        let path = PathBuf::from(std::env::var_os("PLICO_TEST_TRACKS").unwrap());
        let ms = Duration::from_millis;
        let mut view = PlayerView::default();
        view.open(path, Some((ms(4600), false)));
        let wait = crate::view::tests::wait;
        wait(&mut view, &mut |s| {
            s.state == State::Paused && s.frame.is_some()
        });
        let toggle = |view: &mut PlayerView| {
            view.shortcut(
                &KeyEvent::logical(plico::KeyPhase::Down, "l", Modifiers::SHIFT),
                Duration::ZERO,
            )
        };
        assert!(!toggle(&mut view));
        view.playback.as_ref().unwrap().seek(ms(2500));
        wait(&mut view, &mut |s| s.position == ms(2500));
        assert!(toggle(&mut view));
        let range = Loop::Range(Duration::ZERO, ms(4500));
        wait(&mut view, &mut |s| {
            s.region == range && s.state == State::Paused && s.position.is_zero()
        });
        view.playback.as_ref().unwrap().seek(ms(4200));
        wait(&mut view, &mut |s| s.position == ms(4200));
        view.apply(Action::Toggle);
        wait(&mut view, &mut |s| {
            assert_eq!(s.region, range);
            assert!(s.position < ms(4500));
            s.state == State::Playing && s.position < ms(1000)
        });
        assert!(toggle(&mut view));
        wait(&mut view, &mut |s| {
            s.region == Loop::Off && s.state == State::Playing
        });
    }
}
