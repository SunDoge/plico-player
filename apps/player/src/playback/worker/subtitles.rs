use super::*;
use crate::subtitles::{Style, Subtitle};

#[derive(Default)]
pub(super) struct Reader {
    decoder: Option<Captions>,
    plain: Option<crate::ass::Plain>,
    state: Subtitle,
}

impl Reader {
    fn cue_time(&self, at: Duration) -> Option<Duration> {
        let delay = self.state.delay_ms;
        let delta = Duration::from_millis(delay.unsigned_abs().into());
        if delay < 0 {
            Some(at.saturating_add(delta))
        } else {
            at.checked_sub(delta)
        }
    }

    pub(super) fn needs_data(&self, at: Duration) -> bool {
        self.decoder
            .as_ref()
            .is_some_and(|c| self.cue_time(at).is_some_and(|t| c.needs_data(t)))
    }

    fn clear(&mut self) {
        self.decoder = None;
        self.plain = None;
        self.state = Subtitle {
            revision: self.state.revision.wrapping_add(1),
            delay_ms: self.state.delay_ms,
            ..Default::default()
        };
    }

    fn seek(&mut self, at: Duration) -> Result<(), String> {
        let time = self.cue_time(at).unwrap_or_default();
        if let Some(captions) = &mut self.decoder {
            captions.seek(time)?;
        }
        Ok(())
    }

    fn sample(
        &mut self,
        position: Duration,
        size: Option<[u32; 2]>,
        style: Style,
    ) -> Result<bool, String> {
        let at = self.cue_time(position);
        let Some(captions) = &mut self.decoder else {
            return Ok(false);
        };
        let text = at.map_or(Ok(None), |time| captions.at(time))?;
        let catching_up = at.is_some_and(|t| captions.needs_data(t));
        let styled =
            if let (Some(renderer), Some(at), Some(size)) = (&mut captions.styled, at, size) {
                Some(renderer.render(at, size, style)?)
            } else if let (Some(bitmap), Some(at), Some(_)) = (&mut captions.bitmap, at, size) {
                if catching_up { None } else { bitmap.at(at) }
            } else if let (Some(text), Some(size)) = (text.as_deref(), size) {
                Some(crate::ass::Plain::sample(
                    &mut self.plain,
                    text,
                    self.state.caption.as_deref() == Some(text),
                    size,
                    style,
                )?)
            } else {
                None
            };
        let unchanged = match (&self.state.styled, &styled) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if unchanged && self.state.caption == text {
            return Ok(false);
        }
        self.state.caption = text;
        self.state.plain_video = self.plain.is_some();
        self.state.styled = styled;
        Ok(true)
    }
}

impl Session<'_> {
    pub(super) fn initial_subtitles(
        &mut self,
        [primary, secondary]: [Vec<usize>; 2],
        languages: crate::language::Languages,
        external: bool,
    ) {
        use crate::language::Language;
        // Explicit attachments lead. When neither lane has one, reserve a
        // named translation before the automatic primary picks a sidecar.
        let translation_first = !secondary.is_empty()
            || (primary.is_empty() && languages.subtitles == Some(Language::Automatic));
        let mut lanes = [
            (Lane::Primary, primary, languages.subtitles),
            (
                Lane::Secondary,
                secondary,
                languages.secondary.filter(|_| self.video.is_some()),
            ),
        ];
        if translation_first {
            lanes.reverse();
        }
        for (lane, attached, language) in lanes {
            let mut preferred = language
                .map(|lang| self.tracks.subtitle_candidates(lang, external))
                .unwrap_or_default();
            preferred.retain(|i| !attached.contains(i));
            if !attached.is_empty() || !preferred.is_empty() {
                self.try_lane(lane, attached.into_iter().rev().chain(preferred));
            }
        }
    }

    pub(super) fn sync_subtitle(&mut self, lane: Lane, revision: u64, delay_ms: i32) {
        let current = &self.captions[lane as usize].state;
        if current.revision == revision && current.track.is_some() {
            self.adjust_delay(lane, Some(delay_ms.saturating_sub(current.delay_ms)));
        }
    }

    pub(super) fn adjust_delay(&mut self, lane: Lane, delta: Option<i32>) {
        let reader = &mut self.captions[lane as usize];
        let delay = reader.state.adjusted_delay(delta);
        if reader.state.delay_ms == delay {
            return;
        }
        reader.state.delay_ms = delay;
        if let Err(error) = reader.seek(self.position) {
            self.disable_captions(lane, error);
            return;
        }
        publish(self.updates, |s| match lane {
            Lane::Primary => s.primary.delay_ms = delay,
            Lane::Secondary => s.secondary.delay_ms = delay,
        });
    }

    pub(super) fn seek_subtitles(&mut self, at: Duration) {
        for lane in [Lane::Primary, Lane::Secondary] {
            if let Err(error) = self.captions[lane as usize].seek(at) {
                self.disable_captions(lane, error);
            }
        }
    }

    pub(super) fn attach_subtitle(
        &mut self,
        lane: Lane,
        path: &std::path::Path,
    ) -> Result<(), String> {
        let mut tracks = self.tracks.clone();
        let index = Arc::make_mut(&mut tracks).attach(path)?;
        self.open_subtitle(lane, tracks, Some(index))
    }

    pub(super) fn change_charset(
        &mut self,
        lane: Lane,
        index: usize,
        charset: crate::subtitles::Charset,
    ) {
        if self.captions[lane as usize].state.track != Some(index) {
            return;
        }
        // Publish the new metadata and invalidate the transcript only if
        // reopening at the current cue time succeeds.
        let mut tracks = self.tracks.clone();
        Arc::make_mut(&mut tracks).subtitles[index].charset = charset;
        if let Err(error) = self.open_subtitle(lane, tracks, Some(index)) {
            self.report(error);
        }
    }

    pub(super) fn select_subtitle(&mut self, lane: Lane, index: Option<usize>) {
        if let Err(error) = self.open_subtitle(lane, self.tracks.clone(), index) {
            self.report(error);
        }
    }

    pub(super) fn next_subtitle_from(&mut self, first: usize) {
        self.try_lane(Lane::Primary, first..self.tracks.subtitles.len());
    }

    pub(super) fn try_lane(&mut self, lane: Lane, indices: impl IntoIterator<Item = usize>) {
        let other = lane.other();
        let mut failure = None;
        for i in indices {
            if self.captions[other as usize].state.track == Some(i) {
                continue;
            }
            match self.open_subtitle(lane, self.tracks.clone(), Some(i)) {
                Ok(()) => return,
                Err(error) => failure = Some(error),
            }
        }
        self.select_subtitle(lane, None);
        if let Some(error) = failure {
            self.report(error);
        }
    }

    fn open_subtitle(
        &mut self,
        lane: Lane,
        tracks: Arc<Tracks>,
        index: Option<usize>,
    ) -> Result<(), String> {
        if lane == Lane::Secondary && self.video.is_none() {
            return Err("Secondary subtitles require video".into());
        }
        let other = lane.other();
        if index.is_some() && self.captions[other as usize].state.track == index {
            return Err("This subtitle track is already in use".into());
        }
        let reader = &mut self.captions[lane as usize];
        let mut captions = index
            .map(|i| {
                let track = tracks.subtitles.get(i).ok_or("Invalid subtitle track")?;
                Captions::open(
                    track
                        .external
                        .as_deref()
                        .map_or(self.source, ffmpeg::Source::local),
                    track.index,
                    track.charset,
                    reader.cue_time(self.position).unwrap_or_default(),
                )
            })
            .transpose()?;
        if self.video.is_none()
            && let Some(captions) = &mut captions
        {
            captions.styled = None;
        }
        self.tracks = tracks;
        reader.clear();
        reader.decoder = captions;
        reader.state.track = index;
        self.publish_track(lane, None);
        Ok(())
    }

    fn publish_track(&self, lane: Lane, error: Option<String>) {
        let reader = &self.captions[lane as usize];
        publish(self.updates, |s| {
            s.tracks = self.tracks.clone();
            match lane {
                Lane::Primary => s.primary = reader.state.clone(),
                Lane::Secondary => s.secondary = reader.state.clone(),
            }
            if error.is_some() {
                s.error = error;
            }
        });
    }

    // Capture, PiP and the main window see both cues at the same video time.
    pub(super) fn publish_picture(&mut self, picture: Option<Picture>) {
        let size = self.displayed.map(|f| f.transform(self.geometry).size);
        let mut changed = false;
        for lane in [Lane::Primary, Lane::Secondary] {
            let mut style = self.caption_style;
            if lane == Lane::Secondary {
                style.lift = 0;
            }
            match self.captions[lane as usize].sample(self.position, size, style) {
                Ok(update) => changed |= update,
                Err(error) => self.disable_captions(lane, error),
            }
        }
        if picture.is_none() && !changed {
            return;
        }
        publish(self.updates, |s| {
            if let Some(picture) = picture {
                // Never expose new pixels with the old stream metadata.
                if s.tracks.video_index != self.tracks.video_index {
                    s.tracks = self.tracks.clone();
                    s.error = None;
                }
                s.frame = Some(picture);
                s.video_stats = self.video_stats;
                s.position = self.position;
                s.geometry = self.geometry;
            }
            if changed {
                s.primary = self.captions[Lane::Primary as usize].state.clone();
                s.secondary = self.captions[Lane::Secondary as usize].state.clone();
            }
        });
    }

    fn disable_captions(&mut self, lane: Lane, error: String) {
        self.captions[lane as usize].clear();
        self.publish_track(lane, Some(error));
    }
}
