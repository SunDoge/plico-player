use super::*;

pub(super) fn loop_range(
    cue: &Cue,
    timing: Timing,
    duration: Option<Duration>,
) -> Option<(Duration, Duration)> {
    let start = timing.media(cue.start);
    let end = timing.media(cue.end).min(duration.unwrap_or(Duration::MAX));
    (start < end).then_some((start, end))
}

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
            if state.dual_subtitles() {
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
            let timing = subtitle.timing;
            let delay = timing.delay_ms;
            let index = &mut self.indices[lane as usize];
            if index.revision != subtitle.revision {
                text("Reading subtitles…").color(Color::Muted).show(ui);
                return;
            }
            if let Scan::Confirm(error) = &index.scan {
                if let Some(error) = error {
                    text(error.as_str()).color(Color::Danger).wrap(true).show(ui);
                }
                text("Search embedded subtitles").weight(600).show(ui);
                text("This reads the video again over the network. MP4 and MKV files only. The scan stops after about 512 MiB.")
                    .wrap(true).color(Color::Muted).show(ui);
                if button("Index stream").width_full().show(ui).clicked() {
                    index.scan = Scan::Requested;
                    action = Some(Action::Browse(lane));
                }
                return;
            }
            if let Scan::Reading(job) = &index.scan && job.network.is_some() {
                text("Reading stream subtitles…").color(Color::Muted).show(ui);
                if button("Cancel scan").width_full().show(ui).clicked() {
                    job.cancel.store(true, Ordering::Relaxed);
                    action = Some(Action::Browse(lane));
                }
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
                        .tooltip("Save the entire track with this timing as plain text subtitles")
                        .disabled(index.cues.first().is_none_or(|c| c.picture))
                        .show(ui)
                        .clicked()
                    {
                        action = Some(Action::SaveSubtitles(Srt {
                            cues: index.cues.clone(),
                            timing,
                        }));
                    }
                    if button("Reset")
                        .ghost()
                        .disabled(timing == Timing::default())
                        .show(ui)
                        .clicked()
                    {
                        index.calibration = Calibration::Off;
                        action = Some(Action::SyncSubtitle {
                            lane,
                            revision: subtitle.revision,
                            timing: Timing::default(),
                        });
                    }
                });
            if let Some(script) = &index.script
                && button("Export styled ASS…").width_full().show(ui).clicked() {
                action = Some(Action::SaveAss(script.clone(), timing));
            }
            index.calibration.controls(ui, timing);
            if index.matches.is_empty() {
                text("No matching subtitles").color(Color::Muted).show(ui);
                return;
            }
            let at = state.position;
            let start = |i: usize| timing.media(index.cues[index.matches[i]].start);
            let next = index
                .matches
                .partition_point(|&i| timing.media(index.cues[i].start) <= at);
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
                        let target = index.adjacent(at, forward, timing, state.duration, true);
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
            each(0..index.matches.len()).item_height(58.).standalone().reveal(reveal).show(ui, |ui, row_index| {
                let cue_index = index.matches[row_index];
                let cue = &index.cues[cue_index];
                let position = start(row_index);
                let active = position <= at && at < timing.media(cue.end);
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
                        let range = loop_range(cue, timing, state.duration);
                        if let Some(clicked) = controls::loop_button(ui, controls::loop_tool(state, range), ["Loop subtitle", "Clear subtitle loop"]) {
                            action = Some(clicked);
                        }
                        let mark = Mark {
                            media: at,
                            cue: cue.start,
                        };
                        if let Some(timing) = index.calibration.align_button(ui, timing, mark) {
                            action = Some(Action::SyncSubtitle {
                                lane,
                                revision: subtitle.revision,
                                timing,
                            });
                        }
                    });
            });
        });
        action
    }
}
