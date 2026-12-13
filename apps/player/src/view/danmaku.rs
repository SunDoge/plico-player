use super::*;
use source::{Job, Source};
use std::sync::Arc;
use timeline::Track;

mod overlay;
mod source;
mod timeline;

pub(super) const DEFAULT_OPACITY: u8 = 90;

#[derive(Default)]
pub(super) struct Danmaku {
    input: String,
    local: Option<PathBuf>,
    filter: timeline::Filter,
    job: Option<Job>,
    error: Option<&'static str>,
    pub display: Display,
}

#[derive(Clone)]
pub(super) struct Display {
    track: Option<Arc<Track>>,
    visible: bool,
    pub(super) opacity: u8,
    delay: i32,
}

impl Default for Display {
    fn default() -> Self {
        Self {
            track: None,
            visible: true,
            opacity: DEFAULT_OPACITY,
            delay: 0,
        }
    }
}

pub(super) fn page_id(input: &str) -> Option<String> {
    let (id, p) = source::parse_page(input).ok()?;
    Some(if p == 1 {
        id
    } else {
        format!("https://www.bilibili.com/video/{id}?p={p}")
    })
}
pub(super) enum Format {
    Xml,
    Ass,
}

impl PlayerView {
    pub(super) fn save_danmaku(&mut self, format: Format) {
        let display = &self.danmaku.display;
        let Some(track) = display.track.clone() else {
            return;
        };
        let (delay, opacity) = (display.delay, display.opacity);
        let (name, extension) = match format {
            Format::Xml => ("Original Bilibili XML", "xml"),
            Format::Ass => ("Filtered ASS subtitles", "ass"),
        };
        self.export_file(
            "Save danmaku as a new file",
            ".danmaku",
            name,
            extension,
            Box::new(move |path| {
                use std::io::{BufWriter, Write};
                capture::write_subtitle(path, extension, |file| match format {
                    Format::Xml => file.write_all(track.xml.as_bytes()),
                    Format::Ass => track.write_ass(BufWriter::new(file), delay, opacity),
                })
            }),
        );
    }

    pub(super) fn poll_danmaku(&mut self) -> bool {
        if !self.danmaku.poll() {
            return false;
        }
        if self.danmaku.error.is_none()
            && let Some(path) = self.list.files.get(self.list.current)
            && !crate::media::is_url(path)
            && playlist::is_video(path)
        {
            if let Some(file) = &self.danmaku.local {
                self.list.danmaku.insert(self.list.current, file.clone());
            } else {
                self.list.danmaku.remove(&self.list.current);
            }
        }
        true
    }

    pub(super) fn load_xml(&mut self, path: PathBuf) {
        self.panel = Some(Panel::Danmaku);
        self.danmaku.start(Source::Local(path), self.wake.clone());
        self.refresh = true;
    }
}

impl Danmaku {
    pub fn clear(&mut self) {
        let opacity = self.display.opacity;
        *self = Self::default();
        self.display.opacity = opacity;
    }

    pub fn open_attachment(
        &mut self,
        xml: Option<PathBuf>,
        wake: Option<plico_desktop::WakeCallback>,
    ) -> bool {
        if self.local != xml {
            self.clear();
            if let Some(file) = xml {
                self.start(Source::Local(file), wake);
                return true;
            }
        }
        self.local.is_some()
    }

    pub fn discover(&mut self, path: &std::path::Path, wake: Option<plico_desktop::WakeCallback>) {
        if !crate::media::is_url(path) && playlist::is_video(path) {
            self.start(Source::Sidecar(path.to_owned()), wake);
        }
    }

    #[cfg(test)]
    pub fn loaded(&self) -> bool {
        self.display.track.is_some()
    }
    pub fn suggest(&mut self, page: &str, load: bool, wake: Option<plico_desktop::WakeCallback>) {
        if self.input.is_empty() {
            self.input = page.to_owned();
            if load {
                self.start(Source::Page(self.input.clone()), wake.clone());
            }
        }
    }
    pub fn cancel(&mut self) {
        self.job = None;
    }
    pub fn toggle(&mut self) -> bool {
        if self.display.track.is_none() {
            return false;
        }
        self.display.visible = !self.display.visible;
        true
    }
    fn start(&mut self, source: Source, wake: Option<plico_desktop::WakeCallback>) {
        self.cancel();
        self.error = None;
        match Job::start(source, wake) {
            Ok(job) => self.job = Some(job),
            Err(e) => self.error = Some(e),
        }
    }
    pub fn poll(&mut self) -> bool {
        use std::sync::mpsc::TryRecvError;
        let Some(job) = &self.job else { return false };
        match job.rx.try_recv() {
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => self.error = Some("Danmaku loader stopped."),
            Ok(Err(e)) => self.error = Some(e),
            Ok(Ok(None)) => {}
            Ok(Ok(Some(track))) => {
                self.display.track = Some(track);
                if !job.filtering {
                    self.local = job.local.clone();
                    self.filter = timeline::Filter::default();
                    self.display.visible = true;
                    self.display.delay = 0;
                }
            }
        }
        self.job = None;
        true
    }
    #[component]
    pub fn panel(
        &mut self,
        ui: &mut Ui<'_>,
        width: f32,
        wake: Option<plico_desktop::WakeCallback>,
    ) -> Option<Action> {
        let mut action = None;
        sidebar::scroller()
            .width(width)
            .height_full()
            .show(ui, |ui| {
                column().width(width - 16.).gap(10.).show(ui, |ui| {
                    text("Bilibili danmaku").weight(600).show(ui);
                    let submit = text_input("Bilibili video", &mut self.input)
                        .placeholder("BV number or video URL")
                        .width_full()
                        .show(ui)
                        .submitted();
                    let filtering = self.job.as_ref().is_some_and(|job| job.filtering);
                    if self.job.is_some() && !filtering {
                        if button("Cancel loading").width_full().show(ui).clicked() {
                            self.cancel();
                            action = Some(Action::DanmakuChanged);
                        }
                    } else if button("Load from Bilibili").width_full().show(ui).clicked() || submit
                    {
                        self.start(Source::Page(self.input.clone()), wake.clone());
                        action = Some(Action::DanmakuChanged);
                    }
                    if button("Open XML…").width_full().show(ui).clicked() {
                        action = Some(Action::Choose(Picker::Danmaku));
                    }
                    if let Some(error) = self.error {
                        text(error).color(Color::Danger).wrap(true).show(ui);
                    }
                    let display = &mut self.display;
                    let Some(track) = &display.track else { return };
                    text(format!("{} comments", track.len()))
                        .color(Color::Muted)
                        .show(ui);
                    let before = (display.visible, display.opacity, display.delay);
                    checkbox("Show danmaku", &mut display.visible).show(ui);
                    text(format!("Opacity · {}%", display.opacity)).show(ui);
                    let mut opacity = f64::from(display.opacity);
                    slider("Danmaku opacity", &mut opacity, 10.0..=100.)
                        .width_full()
                        .height(24.)
                        .show(ui);
                    display.opacity = opacity.round() as u8;
                    text(format!(
                        "Delay · {:+.1} s",
                        f64::from(display.delay) / 1000.
                    ))
                    .show(ui);
                    row().gap(6.).show(ui, |ui| {
                        for (name, change) in [("−0.5 s", -500), ("Reset", 0), ("+0.5 s", 500)] {
                            if button(name).key(name).show(ui).clicked() {
                                display.delay = if change == 0 {
                                    0
                                } else {
                                    (display.delay + change).clamp(-600_000, 600_000)
                                };
                            }
                        }
                    });
                    if before != (display.visible, display.opacity, display.delay) {
                        action = Some(Action::DanmakuChanged);
                    }
                    let empty = track.len() == 0;
                    if self.job.is_none() || filtering {
                        text("Filter comments").weight(600).show(ui);
                        use timeline::{Area, Pace};
                        choice(
                            ui,
                            "Danmaku area",
                            &mut self.filter.area,
                            &[
                                (Area::Full, "All 12 rows"),
                                (Area::Half, "Top 6 rows"),
                                (Area::Third, "Top 4 rows"),
                            ],
                            width - 16.,
                        );
                        choice(
                            ui,
                            "Scrolling speed",
                            &mut self.filter.pace,
                            &[
                                (Pace::Slow, "Slow scrolling"),
                                (Pace::Normal, "Normal scrolling"),
                                (Pace::Fast, "Fast scrolling"),
                            ],
                            width - 16.,
                        );
                        checkbox("Hide scrolling", &mut self.filter.hide_moving).show(ui);
                        checkbox("Hide top", &mut self.filter.hide_top).show(ui);
                        checkbox("Hide bottom", &mut self.filter.hide_bottom).show(ui);
                        let submit = text_input("Blocked words", &mut self.filter.keywords)
                            .placeholder("Blocked words, comma separated")
                            .width_full()
                            .show(ui)
                            .submitted();
                        let mut apply = false;
                        row().gap(6.).show(ui, |ui| {
                            apply = button("Apply filters").show(ui).clicked() || submit;
                            if button("Clear filters").show(ui).clicked() {
                                self.filter = timeline::Filter::default();
                                apply = true;
                            }
                        });
                        if apply {
                            if self.filter == track.filter {
                                self.cancel();
                                self.error = None;
                            } else if self.filter.keywords.len() > 4096
                                || self.filter.keywords.split([',', '，']).count() > 64
                            {
                                self.error = Some("Use up to 64 blocked words (4 KiB total).");
                            } else {
                                let source = Source::Filter(track.clone(), self.filter.clone());
                                self.start(source, wake);
                            }
                            action = Some(Action::DanmakuChanged);
                        }
                    }
                    if self.job.is_none() {
                        row().gap(6.).show(ui, |ui| {
                            if button("Save XML…").show(ui).clicked() {
                                action = Some(Action::SaveDanmaku(Format::Xml));
                            }
                            if button("Export ASS…").disabled(empty).show(ui).clicked() {
                                action = Some(Action::SaveDanmaku(Format::Ass));
                            }
                        });
                    }
                    if button("Remove danmaku").width_full().show(ui).clicked() {
                        self.clear();
                        action = Some(Action::RemoveDanmaku);
                    }
                });
            });
        action
    }
}

#[cfg(test)]
mod tests;
