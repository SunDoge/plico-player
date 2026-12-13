use super::*;

#[component]
fn field(ui: &mut Ui<'_>, label: &str, value: &str) {
    column().width_full().gap(3.).show(ui, |ui| {
        text(label).font_size(12.).color(Color::Muted).show(ui);
        text(value).wrap(true).show(ui);
    });
}

#[component]
pub(super) fn panel(
    ui: &mut Ui<'_>,
    state: &Snapshot,
    width: f32,
    file: Option<&std::path::Path>,
) -> Option<Action> {
    let mut action = None;
    let tracks = &state.tracks;
    sidebar::scroller()
        .width(width)
        .height_full()
        .show(ui, |ui| {
            column().width(width - 16.).gap(13.).show(ui, |ui| {
                text("Media information").weight(600).show(ui);
                if let Some(title) = &tracks.title {
                    field(ui, "Title", title);
                }
                if let Some(format) = &tracks.container {
                    field(ui, "Container", format);
                }
                if let Some(duration) = state.duration {
                    field(ui, "Duration", &clock_text(duration));
                }
                if tracks.bitrate > 0 {
                    field(
                        ui,
                        "Overall bitrate",
                        &format!("{} kb/s", tracks.bitrate / 1000),
                    );
                }
                if let Some(description) = tracks.video().map(|v| &v.description) {
                    field(ui, "Video", description);
                }
                if let Some(transfer) = tracks.video().and_then(|v| v.hdr) {
                    field(
                        ui,
                        "Dynamic range",
                        &format!("HDR ({transfer}) → SDR (sRGB)"),
                    );
                }
                if let Some(picture) = &state.frame {
                    let path = match picture {
                        #[cfg(target_os = "macos")]
                        Picture::Bitmap(_) if state.videotoolbox => "VideoToolbox · libplacebo",
                        Picture::Bitmap(_) => "FFmpeg software · libplacebo",
                        #[cfg(target_os = "linux")]
                        Picture::External(_) => "Vulkan Video · libplacebo",
                    };
                    field(ui, "Video decoder", path);
                    let stats = state.video_stats;
                    field(
                        ui,
                        "Video frames",
                        &format!(
                            "{} rendered · {} skipped late",
                            stats.rendered, stats.skipped
                        ),
                    );
                    if state.state == State::Playing {
                        field(
                            ui,
                            "Frame selection delay",
                            &format!(
                                "{:.1} ms · media clock",
                                stats.lateness.as_secs_f64() * 1000.
                            ),
                        );
                    }
                }
                if let Some(track) = tracks
                    .audio
                    .iter()
                    .find(|track| Some(track.index) == state.audio)
                {
                    field(
                        ui,
                        "Audio",
                        &format!(
                            "{}\n{}",
                            track.label,
                            track.audio_format.as_deref().unwrap_or_default()
                        ),
                    );
                }
                if let Some(track) = state.primary.track.and_then(|i| tracks.subtitles.get(i)) {
                    field(ui, "Subtitles", &track.label);
                }
                if let Some(track) = state.secondary.track.and_then(|i| tracks.subtitles.get(i)) {
                    field(ui, "Secondary subtitles", &track.label);
                }
                if let Some(file) = file {
                    field(
                        ui,
                        "Location",
                        &crate::media::display(file).to_string_lossy(),
                    );
                    if !crate::media::is_url(file) {
                        if button(location::REVEAL).width_full().show(ui).clicked() {
                            action =
                                Some(Action::File(location::Operation::Reveal, file.to_owned()));
                        }
                        if button(location::COPY).width_full().show(ui).clicked() {
                            action = Some(Action::File(location::Operation::Copy, file.to_owned()));
                        }
                    }
                }
            });
        });
    action
}
