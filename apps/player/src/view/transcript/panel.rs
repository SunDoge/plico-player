use super::*;

impl Transcript {
    #[component]
    pub(in crate::view) fn panel(
        &mut self,
        ui: &mut Ui<'_>,
        state: &Snapshot,
        width: f32,
    ) -> Option<Action> {
        let mut action = None;
        sidebar::list_panel(width).gap(6.).show(ui, |ui| {
            row().width_full().align(Align::Center).show(ui, |ui| {
                text("Subtitles").grow(1.).weight(600).show(ui);
                if button("Tracks").ghost().show(ui).clicked() {
                    action = Some(Action::Panel(Panel::Tracks));
                }
            });
            if !state.seekable || !state.has_subtitles() {
                text("Select subtitles on seekable media.")
                    .wrap(true)
                    .show(ui);
                return;
            }
            let lane = self.active(state);
            if state.primary.track.is_some() && state.secondary.track.is_some() {
                let mut choice = lane as usize;
                if segmented(&mut choice, &["Primary", "Secondary"])
                    .fill_equally()
                    .aria_label("Subtitle search track")
                    .show(ui)
                {
                    action = Some(Action::Browse(if choice == 0 {
                        Lane::Primary
                    } else {
                        Lane::Secondary
                    }));
                    return;
                }
            }
            let subtitle = state.subtitle(lane);
            let delay = subtitle.delay_ms;
            let index = &mut self.indices[lane as usize];
            if index.revision != subtitle.revision {
                text("Reading subtitles…").color(Color::Muted).show(ui);
                return;
            }
            if let Scan::Failed(error) = &index.scan {
                text(error.as_str())
                    .color(Color::Danger)
                    .wrap(true)
                    .show(ui);
                return;
            }
            let input = text_input("Search subtitles", &mut index.query)
                .key((lane as usize, subtitle.revision))
                .placeholder("Search subtitles")
                .width_full()
                .autofocus(true)
                .show(ui);
            if input.changed() {
                index.filter();
            }
            if !matches!(index.scan, Scan::Ready) {
                text("Reading subtitles…").color(Color::Muted).show(ui);
                return;
            }
            row()
                .width_full()
                .align(Align::Center)
                .gap(6.)
                .show(ui, |ui| {
                    fmt!("Delay {delay:+} ms")
                        .color(Color::Muted)
                        .grow(1.)
                        .show(ui);
                    if button("SRT…")
                        .ghost()
                        .padding_x(6.)
                        .tooltip("Save the entire track with this delay as plain text subtitles")
                        .disabled(index.cues.first().is_none_or(|c| c.picture))
                        .show(ui)
                        .clicked()
                    {
                        action = Some(Action::SaveSubtitles(Srt {
                            cues: index.cues.clone(),
                            delay,
                        }));
                    }
                    if button("Reset")
                        .ghost()
                        .disabled(delay == 0)
                        .show(ui)
                        .clicked()
                    {
                        action = Some(Action::SyncSubtitle {
                            lane,
                            revision: subtitle.revision,
                            delay_ms: 0,
                        });
                    }
                });
            if index.matches.is_empty() {
                text("No matching subtitles").color(Color::Muted).show(ui);
                return;
            }
            let at = state.position;
            let start = |i: usize| shifted(index.cues[index.matches[i]].start, delay);
            let next = index
                .matches
                .partition_point(|&i| shifted(index.cues[i].start, delay) <= at);
            let current = next.saturating_sub(1);
            let now = ui.now();
            if input.submitted() {
                // Cues beyond the end are disabled in the list. Wrap to
                // the first reachable result, never seek past the video.
                let reachable = |row| state.duration.is_none_or(|d| start(row) < d);
                let row = if next < index.matches.len() && reachable(next) {
                    next
                } else {
                    0
                };
                if reachable(row) {
                    action = Some(Action::Seek {
                        position: start(row),
                        now,
                    });
                }
            }
            row()
                .width_full()
                .align(Align::Center)
                .gap(4.)
                .show(ui, |ui| {
                    fmt!(
                        "{} {}",
                        index.matches.len(),
                        if index.matches.len() == 1 {
                            "result"
                        } else {
                            "results"
                        }
                    )
                    .grow(1.)
                    .color(Color::Muted)
                    .show(ui);
                    for (label, forward) in [("Previous", false), ("Next", true)] {
                        let target = index.adjacent(at, forward, delay, state.duration, true);
                        if button(label)
                            .key(label)
                            .ghost()
                            .disabled(target.is_none())
                            .show(ui)
                            .clicked()
                            && let Some(position) = target
                        {
                            action = Some(Action::Seek { position, now });
                        }
                    }
                });
            // Repeated reveal requests would cancel scrolling on every playback tick.
            let reveal = ui.local(
                || None,
                |last, _| {
                    let target = (lane, subtitle.revision, current);
                    let moved = last.replace(target) != Some(target);
                    (moved || input.changed()).then_some(current)
                },
            );
            virtual_list_fill(ui, index.matches.len(), 58., reveal, |ui, row_index| {
                let cue_index = index.matches[row_index];
                let cue = &index.cues[cue_index];
                let position = start(row_index);
                let active = position <= at && at < shifted(cue.end, delay);
                row()
                    .size_full()
                    .padding_x(sidebar::FOCUS_SPACE)
                    .gap(6.)
                    .align(Align::Center)
                    .key((lane as usize, subtitle.revision, cue_index))
                    .show(ui, |ui| {
                        let item = button_base(cue.text.as_ref())
                            .width(0.)
                            .min_width(0.)
                            .grow(1.)
                            .height(50.)
                            .radius(8.)
                            .ghost()
                            .padding_x(8.)
                            .disabled(state.duration.is_some_and(|d| position >= d))
                            .tooltip(cue.text.as_ref());
                        let item = if active {
                            item.background(Color::ControlPressed)
                        } else {
                            item
                        };
                        if item
                            .show_children(ui, |ui| {
                                column().width_full().gap(2.).show(ui, |ui| {
                                    text(jump::timestamp(position)).font_size(12.).show(ui);
                                    text(cue.text.replace('\n', " ")).ellipsis(true).show(ui);
                                });
                            })
                            .clicked()
                        {
                            action = Some(Action::Seek { position, now });
                        }
                        let offset = crate::subtitles::Subtitle::sync_offset(at, cue.start);
                        if button("Sync")
                            .ghost()
                            .padding_x(6.)
                            .tooltip(if offset.is_some() {
                                "Align this line with the current playback time"
                            } else {
                                "Choose a line within 60 seconds of the playhead"
                            })
                            .disabled(offset.is_none())
                            .show(ui)
                            .clicked()
                            && let Some(delay_ms) = offset
                        {
                            action = Some(Action::SyncSubtitle {
                                lane,
                                revision: subtitle.revision,
                                delay_ms,
                            });
                        }
                    });
            });
        });
        action
    }
}
