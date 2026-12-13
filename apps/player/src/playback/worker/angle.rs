use super::*;
use crate::playback::VideoStats;

impl Session<'_> {
    pub(super) fn switch_video(&mut self, index: i32) -> Result<(), String> {
        if self.tracks.video_index == Some(index) {
            return Ok(());
        }
        if !self.seekable
            || self.source.io.is_some()
            || !self.tracks.videos.iter().any(|v| v.index == index)
        {
            return Err("Video track unavailable".into());
        }
        self.change_decoder(index)
    }

    pub(super) fn change_decoder(&mut self, index: i32) -> Result<(), String> {
        // Keep the audio queue, clocks, subtitle readers and current decoder
        // intact until a replacement picture is ready at this exact position.
        if let Some(audio) = &self.audio {
            audio.play(false);
        }
        let result = self.replace_video(index);
        self.wall = Instant::now();
        if let Some(audio) = &self.audio {
            audio.play(self.playing && !self.preview);
        }
        result
    }

    fn replace_video(&mut self, index: i32) -> Result<(), String> {
        #[cfg(target_os = "linux")]
        let remote = match &self.video {
            _ if !self.hardware_decode => None,
            Some(Decoder::Vulkan(active)) => Some(active.spare()),
            _ => self.remote.clone(),
        };
        let mut next = Decoder::open(
            self.source.path,
            index,
            self.render_context.clone(),
            #[cfg(target_os = "linux")]
            remote,
        )?;
        let result = self.prepare_picture(&mut next);
        #[cfg(target_os = "linux")]
        if let Some(Decoder::Vulkan(old)) = if result.is_ok() {
            self.video.as_ref()
        } else {
            Some(&next)
        } {
            old.release();
        }
        let (frame, picture) = result?;
        self.video = Some(next);
        self.pending = None;
        self.displayed = Some(frame);
        self.preview = false;
        self.eof = false;
        self.raw_is_displayed = true;
        self.video_stats = VideoStats {
            rendered: 1,
            ..Default::default()
        };
        Arc::make_mut(&mut self.tracks).video_index = Some(index);
        self.publish_picture(Some(picture));
        Ok(())
    }

    fn prepare_picture(&self, video: &mut Decoder) -> Result<(VideoFrame, Picture), String> {
        let at_end = self.duration == Some(self.position);
        let target = if at_end {
            self.position.saturating_sub(Duration::from_micros(1))
        } else {
            self.position
        };
        if !target.is_zero() {
            video.seek(target)?;
        }
        while let Some(frame) = video.next()? {
            if frame.ends_at() > target {
                return Ok((frame, video.render(&frame, self.geometry)?));
            }
        }
        Err("No video frame at this position on the selected track".into())
    }
}
