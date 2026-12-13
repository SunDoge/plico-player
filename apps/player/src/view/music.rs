use super::*;

#[component]
pub(super) fn stage(
    ui: &mut Ui<'_>,
    state: &Snapshot,
    file: Option<&std::path::Path>,
    style: tracks::Style,
) {
    let tracks = &state.tracks;
    let title = tracks
        .title
        .as_deref()
        .or_else(|| file?.file_stem()?.to_str())
        .unwrap_or("Audio");
    // Reserve two lines for the whole track, including silent gaps. Moving
    // the artwork every time the number of lyric lines changes is distracting.
    let reserve = if state.primary.track.is_some() {
        let (font, lift) = tracks::caption_metrics(ui, style, false);
        font * 2.6 + lift + 12.
    } else {
        0.
    };
    let size = (ui.viewport_size()[1] - 340. - reserve).clamp(0., 340.);
    column()
        .width_full()
        .padding(16.)
        .padding_bottom(16. + reserve)
        .gap(8.)
        .align(Align::Center)
        .show(ui, |ui| {
            if size >= 72.
                && let Some(cover) = &tracks.cover
            {
                bitmap(cover)
                    .width_full()
                    .height(size)
                    .fit(plico::ImageFit::Contain)
                    .aria_label("Album artwork")
                    .show(ui);
            }
            text(title)
                .font_size(22.)
                .weight(600)
                .ellipsis(true)
                .show(ui);
            if let Some(artist) = &tracks.artist {
                text(artist).font_size(16.).ellipsis(true).show(ui);
            }
            if let Some(album) = &tracks.album {
                text(album).color(Color::Muted).ellipsis(true).show(ui);
            }
        });
    if let Some(caption) = &state.primary.caption {
        tracks::caption(ui, caption, false, style, Lane::Primary);
    }
}
