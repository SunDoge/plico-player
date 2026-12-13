use super::*;

impl Session<'_> {
    pub(super) fn tool(&mut self, tool: VideoTool) -> Result<(), String> {
        match tool {
            VideoTool::Mark if self.seekable => self.set_loop(self.region.mark(self.position))?,
            VideoTool::ClearLoop => self.set_loop(Loop::Off)?,
            VideoTool::LoopRange(a, b)
                if self.seekable && a < b && self.duration.is_none_or(|limit| b <= limit) =>
            {
                self.set_loop(Loop::Range(a, b))?;
            }
            VideoTool::Frame(forward) if self.seekable => self.step(forward)?,
            VideoTool::VideoSettings(geometry) if self.video.is_some() => {
                let mut picture = None;
                if geometry.deinterlace != self.geometry.deinterlace {
                    if self.raw_is_displayed
                        && let Some(frame) = self.displayed
                    {
                        let frame = frame.at(geometry.deinterlace, self.position);
                        self.displayed = Some(frame);
                        self.pending = frame.following();
                    } else if let Some(frame) = self.pending {
                        self.pending = Some(frame.at(geometry.deinterlace, self.position));
                    }
                }
                if !self.playing
                    && !self.preview
                    && let Some(frame) = self.displayed
                {
                    if self.raw_is_displayed
                        && let Some(video) = &mut self.video
                    {
                        picture = Some(video.render(&frame, geometry)?);
                    } else if self.seekable {
                        // Read-ahead replaced the decoder's raw frame. Recover it once.
                        let at = if (frame.position()..frame.ends_at()).contains(&self.position) {
                            self.position
                        } else {
                            frame.position()
                        };
                        self.seek(at)?;
                    }
                }
                self.geometry = geometry;
                if picture.is_some() {
                    self.publish_picture(picture);
                } else {
                    crate::playback::publish_event(self.updates, |events| {
                        events.snapshot.geometry = geometry;
                        events.update.geometry_changed = true;
                    });
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn set_loop(&mut self, region: Loop) -> Result<(), String> {
        if let Loop::Range(a, _) = region {
            self.seek(a)?;
        }
        self.region = region;
        publish(self.updates, |s| s.region = region);
        Ok(())
    }

    fn step(&mut self, forward: bool) -> Result<(), String> {
        let (Some(current), Some(video)) = (self.displayed, &mut self.video) else {
            return Ok(());
        };
        self.playing = false;
        if let Some(audio) = &self.audio {
            audio.play(false);
        }
        let mode = self.geometry.deinterlace;
        let at = current.position();
        let next = if forward {
            if let Some(frame) = self.pending.take() {
                Some(frame)
            } else if !self.eof {
                self.raw_is_displayed = false;
                video.next()?.map(|frame| frame.first(mode))
            } else {
                None
            }
        } else if self.raw_is_displayed && current.phase == crate::native::Phase::Second {
            Some(current.first(mode))
        } else if !at.is_zero() {
            self.pending = None;
            self.raw_is_displayed = false;
            let before = at.saturating_sub(Duration::from_micros(1));
            video.previous(at)?.map(|frame| frame.at(mode, before))
        } else {
            None
        };
        if let Some(frame) = next {
            let picture = video.render(&frame, self.geometry)?;
            self.video_stats.rendered += 1;
            self.video_stats.lateness = Duration::ZERO;
            self.position = frame.position();
            self.displayed = Some(frame);
            self.pending = frame.following();
            self.raw_is_displayed = true;
            self.preview = false;
            self.eof = false;
            self.ended = false;
            if self.audio.as_ref().is_some_and(Audio::follows_video) {
                // Keep the exact stepped image. Rewind both streams together
                // only when playback resumes, not for every individual step.
                self.stepped = true;
                self.seek_subtitles(self.position);
            } else {
                self.align_streams(self.position)?;
            }
            self.publish_picture(Some(picture));
        }
        self.update_transport();
        Ok(())
    }

    pub(super) fn align_streams(&mut self, target: Duration) -> Result<(), String> {
        if let Some(audio) = &mut self.audio {
            let result = audio.retime(target, self.speed, self.audio_delay_ms, None);
            if let Err(error) = result {
                if self.video.is_none() {
                    return Err(error);
                }
                self.audio = None;
                publish(self.updates, |s| {
                    s.audio_selection(None, None);
                    s.error = Some(error);
                });
            } else {
                audio.play(false);
            }
        }
        self.seek_subtitles(target);
        Ok(())
    }
}
