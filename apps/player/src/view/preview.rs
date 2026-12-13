mod track;
mod worker;

use super::*;
use plico::Bitmap;
use std::{collections::VecDeque, path::Path, thread::JoinHandle};
use worker::{Request, Worker};

// Match the visible channel (8 DIP thumb radius + half its 1.5 DIP stroke).
const INSET: f64 = 8.75;

#[derive(Default)]
pub(super) struct Thumbnails {
    worker: Option<Worker>,
    entered: Option<Duration>,
    target: Option<(Request, Duration)>,
    cache: VecDeque<(Request, Bitmap)>,
}

impl Thumbnails {
    pub fn stop(&mut self) -> Option<JoinHandle<()>> {
        self.cache.clear();
        self.target = None;
        self.entered = None;
        self.worker.take().map(Worker::stop)
    }

    pub fn poll(&mut self) -> bool {
        if let Some(frame) = self.worker.as_ref().and_then(Worker::take) {
            // 24 × 320 × 180 RGBA, at most 5.3 MiB of CPU pixels.
            self.cache.retain(|(key, _)| *key != frame.0);
            self.cache.truncate(23);
            self.cache.push_front(frame);
            return true;
        }
        false
    }

    fn closest(&self, request: Request, tolerance: Duration) -> Option<&Bitmap> {
        self.cache
            .iter()
            .filter(|(key, _)| request.same_view(*key) && key.at.abs_diff(request.at) <= tolerance)
            .min_by_key(|(key, _)| key.at.abs_diff(request.at))
            .map(|(_, image)| image)
    }

    fn lookup(
        &mut self,
        path: &Path,
        request: Request,
        wake: &Option<plico_desktop::WakeCallback>,
    ) -> Option<&Bitmap> {
        if self.worker.is_none() {
            self.worker = Worker::start(path, wake.clone());
        }
        let hit = self.cache.iter().find(|(key, _)| *key == request);
        self.worker
            .as_ref()?
            .request(hit.is_none().then_some(request));
        hit.map(|(_, image)| image)
    }
}

fn hover_time(x: f64, width: f64, duration: f64) -> Duration {
    let fraction = ((x - INSET) / (width - 2. * INSET).max(1.)).clamp(0., 1.);
    Duration::from_secs_f64(duration * fraction)
}

impl PlayerView {
    #[component]
    pub(super) fn seek_bar(
        &mut self,
        ui: &mut Ui<'_>,
        state: &Snapshot,
        position: &mut f64,
        duration: f64,
        enabled: bool,
    ) -> Option<Response> {
        column()
            .height(36.)
            .width_full()
            .shrink(0.)
            .show(ui, |ui| {
                let slider = slider("Playback position", position, 0.0..=duration.max(0.01))
                    .width_full()
                    .height(36.)
                    .step(0.01)
                    .channel_inset(INSET as f32)
                    .retain_value_while_pressed()
                    .disabled(!enabled);
                let (id, (response, interaction)) = ui.widget(track::Track(
                    slider,
                    state.tracks.clone(),
                    duration,
                    self.bookmarks.ticks.clone(),
                ));
                if enabled
                    && !interaction.cancelled
                    && (ui.is_hovered(id) || response.pressed())
                    && let Some((rect, pointer)) = ui.rect_of(id).zip(ui.pointer_position())
                {
                    let x = (pointer.x - rect.x0).clamp(0., rect.width());
                    let at = if response.pressed() {
                        Duration::from_secs_f64(*position)
                    } else {
                        hover_time(x, rect.width(), duration)
                    };
                    self.preview(
                        ui,
                        state,
                        x as f32,
                        rect.width() as f32,
                        at,
                        interaction.fine,
                    );
                } else {
                    self.thumbnails.entered = None;
                    self.thumbnails.target = None;
                    if let Some(worker) = &self.thumbnails.worker {
                        worker.request(None);
                    }
                }
                (!interaction.cancelled).then_some(response)
            })
            .inner
    }

    #[component]
    fn preview(
        &mut self,
        ui: &mut Ui<'_>,
        state: &Snapshot,
        x: f32,
        width: f32,
        at: Duration,
        fine: bool,
    ) {
        let bookmark = self.bookmarks.nearby(
            at,
            state.duration.unwrap_or_default().as_secs_f64() * 5.
                / (f64::from(width) - 2. * INSET).max(1.),
        );
        let chapter = state
            .tracks
            .chapter_at(at)
            .map(|i| state.tracks.chapters[i].title.as_str());
        let chapter = bookmark.as_deref().or(chapter);
        let video = state.tracks.has_video;
        let remote = self.path.as_deref().is_some_and(crate::media::is_url);
        let image = if video
            && let Some(path) = &self.path
            && (!remote || (self.settings.network_previews && state.tracks.network_previews))
        {
            let now = ui.now();
            let show_at = *self.thumbnails.entered.get_or_insert(now) + Duration::from_millis(90);
            if !remote && now < show_at {
                // Crossing the track on the way to controls shouldn't open a second decoder.
                ui.request_rebuild_at(show_at);
                None
            } else {
                let last = state
                    .duration
                    .unwrap_or_default()
                    .saturating_sub(Duration::from_millis(1));
                let request = Request {
                    index: state.tracks.video_index.unwrap_or(-1),
                    at: if fine {
                        at.min(last)
                    } else {
                        Duration::from_millis((at.min(last).as_millis() as u64 / 250) * 250)
                    },
                    // Thumbnails don't upscale. Reuse them across model changes.
                    geometry: crate::playback::VideoSettings {
                        anime4k: Default::default(),
                        ..state.geometry
                    },
                };
                if self.thumbnails.target.is_none_or(|(key, _)| key != request) {
                    self.thumbnails.target = Some((request, now + Duration::from_millis(300)));
                }
                if remote
                    && let Some((_, deadline)) = self.thumbnails.target
                    && now < deadline
                {
                    // Wait for a stable target before opening another HTTP reader.
                    // Moving the pointer or leaving the bar interrupts stale I/O.
                    if let Some(worker) = &self.thumbnails.worker {
                        worker.request(None);
                    }
                    ui.request_rebuild_at(deadline);
                    self.thumbnails.closest(request, Duration::ZERO)
                } else if let Some(image) = self.thumbnails.lookup(path, request, &self.wake) {
                    Some(image)
                } else if let Some((_, deadline)) = self.thumbnails.target
                    && now < deadline
                {
                    // Only bridge nearby samples while the exact one is in flight.
                    let tolerance = if fine {
                        Duration::from_millis(100)
                    } else {
                        Duration::from_secs_f64(
                            (state.duration.unwrap_or_default().as_secs_f64() * 12.
                                / (f64::from(width) - 2. * INSET).max(1.))
                            .clamp(0.5, 30.),
                        )
                    };
                    ui.request_rebuild_at(deadline);
                    self.thumbnails.closest(request, tolerance)
                } else {
                    None
                }
            }
        } else {
            None
        };
        let w = width.min(if fine || video || chapter.is_some() {
            176.
        } else {
            80.
        });
        let h =
            32. + if image.is_some() { 96. } else { 0. } + if chapter.is_some() { 20. } else { 0. };
        let left = (x - w * 0.5).clamp(0., (width - w).max(0.));
        column()
            .absolute(left, -h - 14.)
            .width(w)
            .height(h)
            .padding(6.)
            .radius(8.)
            .align(Align::Center)
            .justify(Justify::Center)
            .show(ui, |ui| {
                controls::control_surface(ui, 8., self.settings.glass_controls);
                if let Some(image) = image {
                    bitmap(image)
                        .width_full()
                        .height(96.)
                        .fit(plico::ImageFit::Contain)
                        .aria_label("Seek preview")
                        .show(ui);
                }
                if let Some(chapter) = chapter {
                    text(chapter)
                        .ellipsis(true)
                        .font_size(12.)
                        .color(Color::Muted)
                        .show(ui);
                }
                text(if fine {
                    format!("Fine · {}", jump::timestamp(at))
                } else {
                    clock_text(at)
                })
                .font_size(13.)
                .weight(600)
                .show(ui);
            });
    }
}

#[cfg(test)]
mod tests;
