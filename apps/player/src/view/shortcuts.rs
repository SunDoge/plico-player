//! The help dialog and event dispatcher use the same logical key bindings.
use super::*;
mod dialog;
mod map;
mod recorder;
pub(super) use dialog::Editor;
pub(super) use map::Keymap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) enum Command {
    Help,
    Open,
    Folder,
    Url,
    Clipboard,
    Save,
    Settings,
    Recent,
    Close,
    Pip,
    Fullscreen,
    AlwaysOnTop,
    Maximize,
    Resize(SizeMode),
    Playlist,
    SearchPlaylist,
    Shuffle,
    Skip(bool),
    Info,
    Equalizer,
    Tracks,
    Volume(bool),
    Bookmark,
    Bookmarks,
    Transcript,
    Cue(bool),
    AudioDelay(i32),
    SubtitleDelay(i32),
    Zoom(i32),
    Video,
    Rotate,
    Capture(bool),
    Chapter(bool),
    Frame(bool),
    Loop,
    Rate(bool),
    Normal,
    Subtitle,
    ToggleSubtitles,
    Soundtrack,
    Audio,
    Toggle,
    SetPlaying(bool),
    Stop,
    Mute,
    Seek(bool),
    Jump,
}

const fn key(name: &'static str) -> Shortcut {
    Shortcut::new(name, Modifiers::empty())
}
const fn ctrl(name: &'static str) -> Shortcut {
    Shortcut::primary(name)
}

struct Binding(&'static str, Command, &'static [Shortcut]);

use Command::*;
const GROUPS: &[(&str, &[Binding])] = &[
    (
        "Playback",
        &[
            Binding("Play or pause", Toggle, &[key("Space"), key(" ")]),
            Binding(
                "Seek backward",
                Seek(false),
                &[key("ArrowLeft").repeating()],
            ),
            Binding("Seek forward", Seek(true), &[key("ArrowRight").repeating()]),
            Binding("Jump to time", Jump, &[ctrl("j")]),
            Binding("Previous chapter", Chapter(false), &[ctrl("ArrowLeft")]),
            Binding("Next chapter", Chapter(true), &[ctrl("ArrowRight")]),
            Binding("Previous frame", Frame(false), &[key(",")]),
            Binding("Next frame", Frame(true), &[key(".")]),
            Binding("Set or clear A–B loop", Loop, &[key("l")]),
            Binding("Slow down", Rate(false), &[key("[")]),
            Binding("Speed up", Rate(true), &[key("]")]),
            Binding("Normal speed", Normal, &[key("0")]),
            Binding("Add bookmark", Bookmark, &[ctrl("b")]),
            Binding("Bookmarks", Bookmarks, &[key("b")]),
        ],
    ),
    (
        "Files and playlist",
        &[
            Binding("Open file or playlist", Open, &[ctrl("o")]),
            Binding("Open folder", Folder, &[ctrl("o").shift()]),
            Binding("Open URL", Url, &[ctrl("u")]),
            Binding("Open from clipboard", Clipboard, &[ctrl("v")]),
            Binding("Recent files", Recent, &[key("h")]),
            Binding("Playlist", Playlist, &[key("p")]),
            Binding("Search playlist", SearchPlaylist, &[ctrl("f").shift()]),
            Binding("Save playlist", Save, &[ctrl("s")]),
            Binding("Toggle shuffle", Shuffle, &[ctrl("s").shift()]),
            Binding("Previous file", Skip(false), &[key("PageUp")]),
            Binding("Next file", Skip(true), &[key("PageDown")]),
        ],
    ),
    (
        "Audio and subtitles",
        &[
            Binding("Volume up", Volume(true), &[key("ArrowUp").repeating()]),
            Binding(
                "Volume down",
                Volume(false),
                &[key("ArrowDown").repeating()],
            ),
            Binding("Mute or unmute", Mute, &[key("m")]),
            Binding("Tracks and chapters", Tracks, &[key("t")]),
            Binding("Audio effects", Equalizer, &[key("e")]),
            Binding("Cycle audio tracks", Audio, &[key("a")]),
            Binding("Load external audio", Soundtrack, &[ctrl("a").shift()]),
            Binding(
                "Advance audio 50 ms",
                AudioDelay(-50),
                &[key("j").repeating()],
            ),
            Binding("Delay audio 50 ms", AudioDelay(50), &[key("k").repeating()]),
            Binding("Cycle subtitles", Subtitle, &[key("s")]),
            Binding(
                "Show or hide subtitles",
                ToggleSubtitles,
                &[key("s").shift()],
            ),
            Binding("Search subtitles", Transcript, &[ctrl("f")]),
            Binding("Previous subtitle", Cue(false), &[key("ArrowLeft").shift()]),
            Binding("Next subtitle", Cue(true), &[key("ArrowRight").shift()]),
            Binding(
                "Advance subtitles 100 ms",
                SubtitleDelay(-100),
                &[key("z").repeating()],
            ),
            Binding(
                "Delay subtitles 100 ms",
                SubtitleDelay(100),
                &[key("x").repeating()],
            ),
        ],
    ),
    (
        "Picture",
        &[
            Binding("Fullscreen", Fullscreen, &[key("f"), key("F11")]),
            Binding("Always on top", AlwaysOnTop, &[ctrl("t")]),
            Binding("Maximize / restore", Maximize, &[ctrl("m").shift()]),
            Binding("Fit window to video", Resize(SizeMode::Fit), &[ctrl("9")]),
            Binding(
                "Half video size",
                Resize(SizeMode::Half),
                &[ctrl("1").shift()],
            ),
            Binding("Actual video size", Resize(SizeMode::Actual), &[ctrl("1")]),
            Binding("Double video size", Resize(SizeMode::Double), &[ctrl("2")]),
            Binding("Picture in picture", Pip, &[ctrl("p")]),
            Binding("Video controls", Video, &[key("v")]),
            Binding("Rotate clockwise", Rotate, &[key("r"), ctrl("r")]),
            Binding(
                "Zoom in",
                Zoom(1),
                &[
                    ctrl("=").repeating(),
                    ctrl("+").repeating(),
                    ctrl("+").shift().repeating(),
                    ctrl("=").shift().repeating(),
                ],
            ),
            Binding("Zoom out", Zoom(-1), &[ctrl("-").repeating()]),
            Binding("Reset zoom and pan", Zoom(0), &[ctrl("0")]),
            Binding("Save frame", Capture(false), &[key("c")]),
            Binding("Save with subtitles", Capture(true), &[key("c").shift()]),
        ],
    ),
    (
        "Player",
        &[
            Binding("Media information", Info, &[key("i")]),
            Binding("Settings", Settings, &[ctrl(",")]),
            Binding("Keyboard shortcuts", Help, &[key("F1")]),
            Binding("Close panel or exit view", Close, &[key("Escape")]),
        ],
    ),
];

pub(super) fn resolve(event: &KeyEvent) -> Option<Command> {
    GROUPS
        .iter()
        .flat_map(|(_, rows)| *rows)
        .find(|binding| binding.2.iter().any(|key| key.matches(event)))
        .map(|binding| binding.1)
}

impl PlayerView {
    pub(super) fn shortcut(&mut self, event: &KeyEvent, now: Duration) -> bool {
        if self.list_review.is_some()
            || self.jump.is_some()
            || self.url.is_some()
            || self.speed_input.is_some()
            || self.shortcut_search.is_some()
        {
            return true;
        }
        let Some(command) = self.keymap.lookup(event) else {
            return false;
        };
        self.run_shortcut(command, now)
    }

    pub(super) fn run_shortcut(&mut self, command: Command, now: Duration) -> bool {
        let loaded = !self.list.files.is_empty();
        let action = match command {
            Help => Action::Shortcuts,
            Open => Action::Choose(Picker::Open),
            Clipboard => Action::Choose(Picker::Clipboard),
            Folder => Action::Choose(Picker::Folder),
            Url => Action::Url,
            Save if loaded => Action::Choose(Picker::SaveList),
            Settings => Action::Panel(Panel::Settings),
            Recent => Action::Panel(Panel::Recent),
            Close if self.panel == Some(Panel::Bookmarks) && self.bookmarks.cancel_edit() => {
                return true;
            }
            Close if self.panel.is_some() => {
                self.panel = None;
                return true;
            }
            Close if self.pip.active() => Action::Pip,
            Close if self.fullscreen => Action::Fullscreen,
            Pip => Action::Pip,
            Fullscreen => Action::Fullscreen,
            Resize(mode) if !self.fullscreen && !self.pip.active() && loaded => {
                Action::Resize(mode)
            }
            Maximize if !self.fullscreen => Action::Maximize,
            AlwaysOnTop => {
                let message = if self.always_on_top {
                    "Normal window level"
                } else {
                    "Always on top"
                };
                self.notify(now, message.into());
                Action::AlwaysOnTop
            }
            Jump => Action::Jump,
            SearchPlaylist if loaded => {
                self.panel = Some(Panel::Playlist);
                self.list.focus_search = true;
                return true;
            }
            Playlist if loaded => Action::Panel(Panel::Playlist),
            Info if loaded => Action::Panel(Panel::Info),
            Equalizer if loaded => Action::Panel(Panel::Equalizer),
            Tracks if loaded => Action::Panel(Panel::Tracks),
            Shuffle if self.list.files.len() > 1 => {
                self.apply(Action::Shuffle);
                let on = self.list.shuffled();
                self.notify(now, if on { "Shuffle on" } else { "Shuffle off" }.into());
                return true;
            }
            Skip(forward) if loaded => Action::Skip(forward),
            Volume(up) if self.playback.is_some() => {
                let level = self.settings.volume.step(up);
                self.notify(now, format!("Volume {level}%"));
                Action::Volume(level)
            }
            _ => {
                let Some(player) = &self.playback else {
                    return false;
                };
                let state = player.snapshot();
                if state.state == State::Failed {
                    return false;
                }
                let Some(action) = self.media_command(command, &state, now) else {
                    return false;
                };
                action
            }
        };
        let handled = self.apply(action);
        if command == Mute {
            self.notify(now, format!("Volume {}%", self.settings.volume.level()));
        }
        handled
    }

    fn media_command(
        &mut self,
        command: Command,
        state: &Snapshot,
        now: Duration,
    ) -> Option<Action> {
        Some(match command {
            Toggle => Action::Toggle,
            SetPlaying(playing) => Action::SetPlaying(playing),
            Stop => Action::Stop,
            Mute => Action::Mute,
            Seek(forward) => return self.relative_seek(state, forward, now),
            Bookmark if self.bookmarks.available(state) => Action::Bookmark(now),
            Bookmarks if self.bookmarks.available(state) => Action::Panel(Panel::Bookmarks),
            Transcript if state.seekable && state.has_subtitles() => {
                Action::Panel(Panel::Transcript)
            }
            Cue(forward) if state.seekable && state.has_subtitles() => Action::StepCue(forward),
            AudioDelay(delta) if state.can_sync_audio() => {
                let ms = crate::playback::audio_offset(state.audio_delay_ms, Some(delta));
                self.notify(now, format!("Audio delay {ms:+} ms"));
                Action::AudioDelay(Some(delta))
            }
            SubtitleDelay(delta) if state.has_subtitles() => {
                let lane = self.transcript.active(state);
                let ms = state.subtitle(lane).adjusted_delay(Some(delta));
                let label = match lane {
                    Lane::Primary => "Subtitle",
                    Lane::Secondary => "Secondary subtitle",
                };
                self.notify(now, format!("{label} delay {ms:+} ms"));
                Action::Delay(lane, Some(delta))
            }
            Zoom(steps) if state.frame.is_some() => {
                let delta = Navigation {
                    reset: steps == 0,
                    steps,
                    ..Default::default()
                };
                let percent = state.geometry.zoom.navigate(delta).percent();
                self.notify(now, format!("Zoom {percent}%"));
                Action::Navigate(delta)
            }
            Video => Action::Panel(Panel::Video),
            Rotate if state.tracks.has_video => {
                let mut geometry = state.geometry;
                geometry.turns = (geometry.turns + 1) % 4;
                Action::Tool(VideoTool::VideoSettings(geometry))
            }
            Capture(true) => Action::CaptureSubtitles,
            Capture(false) => Action::Capture,
            Chapter(forward) if state.seekable => {
                let index = state
                    .tracks
                    .chapter_target(self.timeline_position(state), forward)?;
                let chapter = &state.tracks.chapters[index];
                self.notify(
                    now,
                    format!("{}   {}", clock_text(chapter.start), chapter.title),
                );
                Action::Seek {
                    position: chapter.start,
                    now,
                }
            }
            Frame(forward) if state.seekable && state.tracks.has_video => {
                Action::Tool(VideoTool::Frame(forward))
            }
            Loop if state.seekable => Action::Tool(VideoTool::Mark),
            Rate(up) => {
                let next = self.settings.speed.step(up);
                self.notify(now, format!("Speed {}", next.label()));
                Action::Speed(next)
            }
            Normal => {
                self.notify(now, "Speed 1×".into());
                Action::Speed(crate::playback::Speed::NORMAL)
            }
            ToggleSubtitles if state.has_subtitles() => {
                let next = self.visibility.toggled_all(state);
                self.notify(
                    now,
                    if next.muted() {
                        "Subtitles hidden"
                    } else {
                        "Subtitles visible"
                    }
                    .into(),
                );
                Action::Visibility(next)
            }
            Subtitle if !state.tracks.subtitles.is_empty() => Action::CycleSubtitle,
            Soundtrack if state.seekable && state.tracks.has_video => Action::Choose(Picker::Audio),
            Audio if !state.tracks.audio.is_empty() => {
                let list = &state.tracks.audio;
                let next = list
                    .iter()
                    .position(|t| Some(t.index) == state.audio)
                    .map_or(0, |i| (i + 1) % list.len());
                Action::Audio(Some(list[next].index))
            }
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests;
