use super::*;
use std::{ffi::CString, path::Path};

impl Session<'_> {
    pub(super) fn switch_output(&mut self, id: crate::audio::OutputId) -> Result<(), String> {
        if let Some(mut audio) = self.audio.take() {
            let shared = audio.follows_video();
            let result = audio.switch_output(
                id.clone(),
                self.equalizer,
                self.position,
                self.audio_delay_ms,
                || {
                    if !self.seekable {
                        return Err(
                            "This output requires a different sample rate on a live stream".into(),
                        );
                    }
                    if shared {
                        self.seek_video(self.position, self.audio_delay_ms)?;
                    }
                    Ok(())
                },
            );
            audio.play(self.playing && !self.preview);
            self.audio = Some(audio);
            result?;
            self.wall = Instant::now();
        }
        self.output = id.clone();
        publish(self.updates, |s| {
            s.output = id;
            s.disconnected = false;
            s.error = None;
        });
        Ok(())
    }

    pub(super) fn retime_audio(
        &mut self,
        speed: Speed,
        delay: i32,
        replacement: Option<ffmpeg::Decoder>,
    ) -> Result<(), String> {
        if self.audio.is_some() {
            let shared = replacement.as_ref().map_or_else(
                || self.audio.as_ref().is_some_and(Audio::follows_video),
                ffmpeg::Decoder::follows_video,
            );
            if shared && self.seekable && self.displayed.is_some() {
                self.seek_video(self.position, delay)?;
            }
            if let Some(audio) = &mut self.audio {
                audio.retime(self.position, speed, delay, replacement)?;
                if self.preview {
                    audio.play(false);
                }
            }
        }
        self.wall = Instant::now();
        Ok(())
    }

    fn install_audio(&mut self, decoder: ffmpeg::Decoder) -> Result<(), String> {
        if self.audio.is_some() {
            return self.retime_audio(self.speed, self.audio_delay_ms, Some(decoder));
        }
        let mut audio = Audio::from_decoder(decoder, self.output.clone())?;
        audio.set_gain(self.gain);
        audio.set_mix(self.mix);
        audio.set_equalizer(self.equalizer);
        if audio.follows_video() && self.seekable {
            self.seek_video(self.position, self.audio_delay_ms)?;
        }
        audio.retime(self.position, self.speed, self.audio_delay_ms, None)?;
        self.audio = Some(audio);
        self.wall = Instant::now();
        Ok(())
    }

    pub(super) fn switch_audio(&mut self, index: Option<i32>) -> Result<(), String> {
        let Some(index) = index else {
            if self.video.is_none() {
                return Err("Use mute to silence an audio file".into());
            }
            self.audio = None;
            self.wall = Instant::now();
            return Ok(());
        };
        if self.updates.lock().unwrap().snapshot.audio == Some(index) {
            return Ok(());
        }
        let track = self
            .tracks
            .audio
            .iter()
            .find(|t| t.index == index)
            .ok_or("Unknown audio track")?;
        let decoder = if let Some(path) = &track.external {
            ffmpeg::Input::from_source(ffmpeg::Source::local(path))?.audio_track(track.stream)?
        } else if let Some(shared) = &self.shared {
            shared.audio(index)?
        } else {
            ffmpeg::Input::from_source(self.source)?.audio_track(index)?
        };
        self.install_audio(decoder)
    }

    pub(super) fn attach_audio(&mut self, file: &Path) -> Result<i32, String> {
        if !self.seekable || self.video.is_none() {
            return Err("External audio requires a seekable video".into());
        }
        let file = file.canonicalize().map_err(|e| e.to_string())?;
        if !file.is_file() {
            return Err("Choose a local audio file".into());
        }
        let path = CString::new(file.as_os_str().as_encoded_bytes()).map_err(|e| e.to_string())?;
        let input = ffmpeg::Input::from_source(ffmpeg::Source::local(&path))?;
        if !input.info().1 {
            return Err("Choose a seekable audio file".into());
        }
        let tracks = input.tracks();
        let stream = tracks
            .preferred_audio(self.audio_language)
            .ok_or("No playable audio track")?;
        let mut audio = self.tracks.audio.clone();
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        // Keep existing IDs stable when a file is loaded again.
        let mut next = audio.iter().map(|t| t.index).min().unwrap_or(0).min(0);
        audio.retain(|t| t.external.as_ref() != Some(&path));
        let mut selected = None;
        for mut track in tracks.audio {
            track.index = match self
                .tracks
                .audio
                .iter()
                .find(|t| t.external.as_ref() == Some(&path) && t.stream == track.stream)
            {
                Some(existing) => existing.index,
                None => {
                    next = next.checked_sub(1).ok_or("Too many audio tracks")?;
                    next
                }
            };
            if track.stream == stream {
                selected = Some(track.index);
            }
            track.label = format!("{name} · {}", track.label);
            track.external = Some(path.clone());
            audio.push(track);
        }
        let index = selected.ok_or("Unknown audio stream")?;
        // Commit the menu only after opening and positioning the decoder succeeds.
        self.install_audio(input.audio_track(stream)?)?;
        Arc::make_mut(&mut self.tracks).audio = audio;
        Ok(index)
    }
}
