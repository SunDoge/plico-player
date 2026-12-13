use super::controls::icon_button;
use super::*;
use crate::icons::*;

impl PlayerView {
    #[component]
    pub(super) fn welcome(&mut self, ui: &mut Ui<'_>) {
        column()
            .width_full()
            .gap(16.)
            .align(Align::Center)
            .show(ui, |ui| {
                if ui.viewport_size()[1] >= 390. {
                    svg(&MONITOR_PLAY)
                        .size(44., 44.)
                        .color(Color::Muted)
                        .show(ui);
                }
                text("Open a media file")
                    .font_size(22.)
                    .weight(600)
                    .show(ui);
                text("Drop media, a folder or a playlist here.")
                    .font_size(13.)
                    .color(Color::Muted)
                    .show(ui);
                row().gap(6.).align(Align::Center).show(ui, |ui| {
                    if button("Open file…")
                        .icon(&FOLDER_OPEN)
                        .primary()
                        .height(38.)
                        .disabled(self.chooser.is_some())
                        .show(ui)
                        .clicked()
                    {
                        self.pending = Some(Action::Choose(Picker::Open));
                    }
                    if button("URL…")
                        .icon(&LINK_2)
                        .aria_label("Open URL…")
                        .height(38.)
                        .show(ui)
                        .clicked()
                    {
                        self.pending = Some(Action::Url);
                    }
                    if button("Folder…")
                        .icon(&FOLDER)
                        .aria_label("Open folder…")
                        .height(38.)
                        .disabled(self.chooser.is_some())
                        .show(ui)
                        .clicked()
                    {
                        self.pending = Some(Action::Choose(Picker::Folder));
                    }
                });
            });
    }

    #[component]
    pub(super) fn header(&mut self, ui: &mut Ui<'_>, state: &Snapshot, title: &str) {
        let loaded = !self.list.files.is_empty();
        toolbar()
            .aria_label("Player tools")
            .padding(0.)
            .gap(3.)
            .radius(0.)
            .height(36.)
            .shrink(0.)
            .background(Color::Rgba(0))
            .border(0., Color::Surface)
            .show(ui, |ui| {
                if (loaded || self.load_error.is_some())
                    && icon_button("Open file…", &FOLDER_OPEN)
                        .disabled(self.chooser.is_some())
                        .show(ui)
                        .clicked()
                {
                    self.pending = Some(Action::Choose(Picker::Open));
                }
                column()
                    .width(0.)
                    .min_width(104.)
                    .grow(1.)
                    .padding_x(4.)
                    .show(ui, |ui| {
                        text(title)
                            .font_size(14.)
                            .weight(600)
                            .ellipsis(true)
                            .show(ui);
                    });
                if let Some(panel) = self.panel
                    && icon_button("Close panel", &X)
                        .tooltip("Close panel (Esc)")
                        .show(ui)
                        .clicked()
                {
                    self.pending = Some(Action::Panel(panel));
                }
                if loaded {
                    let (label, icon) = if self.fullscreen {
                        ("Exit fullscreen", &MINIMIZE)
                    } else {
                        ("Fullscreen", &MAXIMIZE)
                    };
                    if icon_button(label, icon)
                        .tooltip(format!(
                            "{} ({})",
                            label,
                            self.keymap.label(shortcuts::Command::Fullscreen)
                        ))
                        .show(ui)
                        .clicked()
                    {
                        self.pending = Some(Action::Fullscreen);
                    }
                    if !state.music()
                        && icon_button(
                            if self.pip.active() {
                                "Return video"
                            } else {
                                "Picture in picture"
                            },
                            &PICTURE_IN_PICTURE_2,
                        )
                        .disabled(state.frame.is_none())
                        .show(ui)
                        .clicked()
                    {
                        self.pending = Some(Action::Pip);
                    }
                }
                let video = if state.music() {
                    ("Loop", &REPEAT)
                } else {
                    ("Video", &SLIDERS_HORIZONTAL)
                };
                for (panel, label, icon) in [
                    (Panel::Playlist, "Playlist", &LIST_VIDEO),
                    (Panel::Tracks, "Tracks and subtitles", &CAPTIONS),
                    (Panel::Video, video.0, video.1),
                    (Panel::Equalizer, "Equalizer", &AUDIO_LINES),
                    (Panel::Info, "Media information", &INFO),
                    (Panel::Recent, "Recent", &CLOCK_ARROW_LEFT),
                    (Panel::Settings, "Settings", &SETTINGS),
                ] {
                    if !loaded && !matches!(panel, Panel::Settings | Panel::Recent) {
                        continue;
                    }
                    let active = self.panel == Some(panel);
                    let tool = icon_button(label, icon).key(label).aria_expanded(active);
                    let tool = if active {
                        tool.background(Color::ControlPressed)
                    } else {
                        tool
                    };
                    if tool.show(ui).clicked() {
                        self.pending = Some(Action::Panel(panel));
                    }
                }
            });
    }
}
