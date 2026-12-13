use super::*;
mod resolve;
mod subtitle;
use resolve::State;

#[derive(Default)]
pub(super) struct Dialog {
    input: String,
    web: bool,
    comments: bool,
    refresh: bool,
    max_height: Option<u16>,
    lane: Option<Lane>,
    download: Option<subtitle::Download>,
    error: Option<&'static str>,
    lookup: Option<(PathBuf, State)>,
}

impl Dialog {
    pub(super) fn session_bound(&self) -> bool {
        self.is_subtitle() || self.refresh
    }

    #[component]
    fn quality(&mut self, ui: &mut Ui<'_>) {
        let options = [
            (None, "Best available"),
            (Some(2160), "Up to 2160p"),
            (Some(1440), "Up to 1440p"),
            (Some(1080), "Up to 1080p"),
            (Some(720), "Up to 720p"),
            (Some(480), "Up to 480p"),
            (Some(360), "Up to 360p"),
        ];
        let width = (ui.viewport_width() - 72.).clamp(160., 480.);
        if choice(ui, "Stream quality", &mut self.max_height, &options, width) {
            self.lookup = None;
        }
    }
}

impl PlayerView {
    pub(super) fn refresh_page(&mut self) {
        if let Some(entry) = self.list.current_web() {
            self.url = Some(Dialog {
                web: true,
                refresh: true,
                input: entry.page.to_string_lossy().into_owned(),
                comments: entry.load_danmaku,
                max_height: entry.max_height,
                ..Default::default()
            });
        }
    }

    pub(super) fn replace_stream(&mut self, path: PathBuf, entry: playlist::WebEntry) {
        // The queue can advance while the external process is running.
        if !self
            .list
            .current_web()
            .is_some_and(|old| old.page == entry.page)
            || self.list.files.get(self.list.current) != self.path.as_ref()
        {
            return;
        }
        let Some(checkpoint) = self.playback.as_ref().and_then(Playback::stream_checkpoint) else {
            return;
        };
        self.list.replace_stream(path.clone(), entry);
        let (at, playing) = checkpoint.transport;
        self.open_session(path, Some(at), playing, checkpoint.settings);
    }

    pub(super) fn resolve_page(&mut self, page: PathBuf) {
        let Some(dialog) = self.url.as_mut() else {
            return;
        };
        let (state, thread) = resolve::start(page.clone(), dialog.max_height, self.wake.clone());
        dialog.lookup = Some((page, state));
        self.stopping.retain(|t| !t.is_finished());
        self.stopping.extend(thread);
    }

    pub(super) fn poll_page(&mut self) {
        self.poll_subtitle();
        if let Some((_, state)) = self.url.as_mut().and_then(|d| d.lookup.as_mut()) {
            self.refresh |= state.poll();
        }
    }

    #[component]
    pub(super) fn url_dialog(&mut self, ui: &mut Ui<'_>) {
        let refresh = self.url.as_ref().is_some_and(|dialog| dialog.refresh);
        let mut close = false;
        let mut open = None;
        let mut append = false;
        let mut web = None;
        let mut resolve = None;
        let mut fetch = None;
        let title = match self.url.as_ref().and_then(|d| d.lane) {
            Some(Lane::Primary) => "Load subtitles from URL",
            Some(Lane::Secondary) => "Load secondary subtitles from URL",
            None if refresh => "Refresh web stream",
            None => "Open URL",
        };
        let response = modal(title, self.url.is_some())
            .width((ui.viewport_width() - 32.).clamp(200., 520.))
            .show(ui, |ui| {
                let Some(dialog) = self.url.as_mut() else {
                    return;
                };
                text(title).font_size(18.).weight(600).show(ui);
                let subtitle = dialog.is_subtitle();
                let (label, example) = if subtitle {
                    ("Subtitle URL", "https://example.org/subtitles.srt")
                } else {
                    ("Media URL", "https://example.org/video.mp4")
                };
                let submit = if refresh {
                    let origin = dialog.input.split('/').nth(2).unwrap_or_default();
                    text(format!("Source · {origin}")).wrap(true).show(ui);
                    false
                } else {
                    let response = text_input(label, &mut dialog.input)
                        .width_full()
                        .placeholder(example)
                        .disabled(dialog.download.is_some())
                        .show(ui);
                    if response.changed() {
                        dialog.error = None;
                        if !subtitle && danmaku::page_id(&dialog.input).is_some() {
                            dialog.web = true;
                        }
                    }
                    response.submitted()
                };
                if !subtitle && !refresh {
                    checkbox("Web page (yt-dlp)", &mut dialog.web).show(ui);
                }
                let bili = dialog
                    .web
                    .then(|| danmaku::page_id(&dialog.input))
                    .flatten();
                if dialog.web {
                    dialog.quality(ui);
                }
                if bili.is_some() && !refresh {
                    checkbox("Load Bilibili danmaku", &mut dialog.comments).show(ui);
                } else if !refresh {
                    dialog.comments = false;
                }
                let mut target = match bili.as_deref() {
                    Some(id) if id.starts_with("BV") && dialog.input.trim().starts_with("BV") => {
                        crate::media::parse(&format!("https://www.bilibili.com/video/{id}/"))
                    }
                    _ => crate::media::parse(&dialog.input),
                };
                if !dialog.web
                    || dialog
                        .lookup
                        .as_ref()
                        .is_some_and(|(page, _)| target.as_ref().ok() != Some(page))
                {
                    dialog.lookup = None;
                }
                let mut pending = dialog.download.is_some();
                let mut needs_lookup = dialog.web;
                let mut error = target
                    .as_ref()
                    .err()
                    .copied()
                    .filter(|_| !dialog.input.is_empty());
                let mut message =
                    "Stream a direct media link. URLs are excluded from Recent.".to_owned();
                if subtitle {
                    error = dialog.error.or(error);
                    message = if pending {
                        "Downloading subtitles…"
                    } else {
                        "SRT, VTT, ASS, SSA or LRC up to 4 MiB. Kept for this session only."
                    }
                    .into();
                } else if dialog.web {
                    message = "Resolve with yt-dlp, then confirm the media sources.".into();
                    match dialog.lookup.as_ref() {
                        Some((_, State::Pending { .. })) => {
                            pending = true;
                            message = "Looking for a playable stream…".into();
                        }
                        Some((page, State::Done(Ok(stream)))) => {
                            needs_lookup = false;
                            let origin = stream
                                .video
                                .to_str()
                                .and_then(|url| url.split('/').nth(2))
                                .unwrap_or_default();
                            message = format!("Stream from {origin}");
                            if let Some(audio) = &stream.audio {
                                let host = audio
                                    .to_str()
                                    .and_then(|u| u.split('/').nth(2))
                                    .unwrap_or_default();
                                message = format!("Video from {origin} · Audio from {host}");
                            }
                            if let Some(height) = stream.height {
                                message = format!("{height}p · {message}");
                            }
                            web = Some(playlist::WebEntry {
                                page: page.clone(),
                                max_height: dialog.max_height,
                                title: stream.title.clone(),
                                audio: stream.audio.clone(),
                                bili,
                                load_danmaku: dialog.comments,
                            });
                            target = Ok(stream.video.clone());
                        }
                        Some((_, State::Done(Err(e)))) => error = Some(e),
                        None => {}
                    }
                }
                text(error.unwrap_or(&message))
                    .font_size(13.)
                    .color(if error.is_some() {
                        Color::Danger
                    } else {
                        Color::Muted
                    })
                    .wrap(true)
                    .show(ui);
                row()
                    .width_full()
                    .gap(8.)
                    .justify(Justify::End)
                    .show(ui, |ui| {
                        close = button("Cancel").ghost().show(ui).clicked();
                        if !refresh && !subtitle && !needs_lookup && !self.list.files.is_empty() {
                            append = button("Add to playlist")
                                .disabled(target.is_err())
                                .show(ui)
                                .clicked();
                        }
                        let clicked = button(if subtitle {
                            "Load"
                        } else if needs_lookup {
                            "Resolve"
                        } else if refresh {
                            "Apply stream"
                        } else {
                            "Open"
                        })
                        .primary()
                        .disabled(pending || target.is_err())
                        .show(ui)
                        .clicked();
                        if !pending && (submit || clicked || append) {
                            if subtitle {
                                fetch = target.ok();
                            } else if needs_lookup {
                                resolve = target.ok();
                            } else {
                                open = target.ok();
                            }
                        }
                    });
            });
        if response.dismissed() || close || open.is_some() {
            self.url = None;
            ui.request_rebuild();
            if let Some(path) = open.filter(|_| !response.dismissed() && !close) {
                self.pending = Some(if let Some(extra) = web {
                    if refresh {
                        Action::ReplaceStream(path, extra)
                    } else {
                        Action::WebMedia(path, extra, append)
                    }
                } else if append {
                    Action::Append(vec![path])
                } else {
                    Action::Open(vec![path])
                });
            }
        } else if let Some(url) = fetch {
            self.pending = Some(Action::FetchSubtitle(url));
        } else if let Some(page) = resolve {
            self.pending = Some(Action::ResolvePage(page));
        }
    }
}

#[cfg(test)]
mod tests;
