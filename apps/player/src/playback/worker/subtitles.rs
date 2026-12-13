use super::*;
mod watch;
use crate::subtitles::{Style, Subtitle, Timing};

#[derive(Default)]
pub(super) struct Reader {
    decoder: Option<Captions>,
    plain: Option<crate::ass::Plain>,
    state: Subtitle,
    watch: Option<watch::Watch>,
}

fn lane_style(styles: crate::subtitles::Styles, lane: Lane) -> Style {
    let mut style = styles.for_lane(lane);
    // Secondary placement is measured from the top in the compositor.
    // Do not also apply libass's bottom-relative offset.
    if lane == Lane::Secondary {
        style.lift = 0;
    }
    style
}

impl Reader {
    fn cue_time(&self, at: Duration) -> Option<Duration> {
        self.state.timing.cue(at)
    }

    pub(super) fn needs_data(&self, at: Duration) -> bool {
        self.decoder
            .as_ref()
            .is_some_and(|c| self.cue_time(at).is_some_and(|t| c.needs_data(t)))
    }

    pub(super) fn gathering_subtitles(&self, at: Duration) -> bool {
        self.decoder
            .as_ref()
            .is_some_and(Captions::gathering_events)
            && self.needs_data(at)
    }

    fn replacement(&self, track: Option<usize>, decoder: Option<Captions>) -> Self {
        // A reader can move between lanes. Independent lane counters would
        // alias the other reader's transcript and pending sync commands.
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT_REVISION: AtomicU64 = AtomicU64::new(1);
        Self {
            decoder,
            watch: None,
            plain: None,
            state: Subtitle {
                revision: NEXT_REVISION.fetch_add(1, Ordering::Relaxed),
                timing: self.state.timing,
                track,
                ..Default::default()
            },
        }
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
        let scanning = catching_up && captions.gathering_events();
        let text = if scanning { None } else { text };
        let styled =
            if let (Some(renderer), Some(at), Some(size)) = (&mut captions.styled, at, size) {
                // Publish overlapping events together after the scan.
                if scanning {
                    None
                } else {
                    Some(renderer.render(at, size, style)?)
                }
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
    pub(super) fn caption_versions(&self) -> [(u64, Timing); 2] {
        self.captions
            .each_ref()
            .map(|reader| (reader.state.revision, reader.state.timing))
    }

    fn restore_lane(
        &mut self,
        lane: Lane,
        choice: &crate::playback::caption_setup::Selection,
    ) -> bool {
        let Some(index) = choice.resolve(&self.tracks.subtitles) else {
            return false;
        };
        let mut tracks = self.tracks.clone();
        if let Some(i) = index
            && choice.charset() != tracks.subtitles[i].charset
        {
            Arc::make_mut(&mut tracks).subtitles[i].charset = choice.charset();
        }
        self.set_timing(lane, choice.timing());
        if index.is_none() || self.open_subtitle(lane, tracks, index).is_ok() {
            return true;
        }
        self.set_timing(lane, Timing::default());
        false
    }

    pub(super) fn initial_subtitles(
        &mut self,
        [primary, secondary]: [Vec<usize>; 2],
        external: bool,
        saved: crate::playback::CaptionSetup,
    ) {
        use crate::language::Language;
        let languages = self.languages;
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
        // Restore both manual choices before automatic selection can claim either.
        let mut restored = [false; 2];
        for (i, choice) in saved.0.iter().enumerate() {
            if let Some(choice) = choice {
                let lane = [Lane::Primary, Lane::Secondary][i];
                restored[i] = self.restore_lane(lane, choice);
            }
        }
        for (lane, mut attached, language) in lanes {
            if restored[lane as usize] {
                continue;
            }
            for index in &mut attached {
                *index = self.attachment_index(lane, &self.tracks, *index);
            }
            let mut preferred = language
                .map(|lang| self.tracks.subtitle_candidates(lang, external))
                .unwrap_or_default();
            preferred.retain(|i| !attached.contains(i));
            if !attached.is_empty() || !preferred.is_empty() {
                self.try_lane(lane, attached.into_iter().rev().chain(preferred));
            }
        }
    }

    pub(super) fn sync_subtitle(&mut self, lane: Lane, revision: u64, timing: Timing) {
        let current = &self.captions[lane as usize].state;
        if current.revision == revision && current.track.is_some() {
            self.set_timing(lane, timing);
        }
    }

    pub(super) fn adjust_delay(&mut self, lane: Lane, delta: Option<i32>) {
        self.set_timing(
            lane,
            self.captions[lane as usize].state.timing.adjusted(delta),
        );
    }

    fn set_timing(&mut self, lane: Lane, timing: Timing) {
        let reader = &mut self.captions[lane as usize];
        if reader.state.timing == timing {
            return;
        }
        reader.state.timing = timing;
        if let Err(error) = reader.seek(self.position) {
            self.disable_captions(lane, error);
            return;
        }
        publish(self.updates, |s| match lane {
            Lane::Primary => s.primary.timing = timing,
            Lane::Secondary => s.secondary.timing = timing,
        });
    }

    pub(super) fn seek_subtitles(&mut self, at: Duration) {
        for lane in [Lane::Primary, Lane::Secondary] {
            if let Err(error) = self.captions[lane as usize].seek(at) {
                self.disable_captions(lane, error);
            }
        }
    }

    // An explicit file wins even with automatic selection disabled. Within
    // that file, prefer the requested language, then the first free stream.
    fn attachment_index(&self, lane: Lane, tracks: &Tracks, first: usize) -> usize {
        let track = &tracks.subtitles[first];
        if track.stream < 0 || track.external.is_none() {
            return first;
        }
        let occupied = self.captions[lane.other() as usize].state.track;
        let language = match lane {
            Lane::Primary => self.languages.subtitles,
            Lane::Secondary => self.languages.secondary,
        }
        .unwrap_or_default();
        tracks
            .subtitles
            .iter()
            .enumerate()
            .filter(|(i, t)| Some(*i) != occupied && t.external == track.external)
            .min_by_key(|(_, t)| language.rank(t.language).unwrap_or(u8::MAX))
            .map_or(first, |(i, _)| i)
    }

    pub(super) fn attach_subtitle(
        &mut self,
        lane: Lane,
        attach: impl FnOnce(&mut Tracks) -> Result<usize, String>,
    ) -> Result<(), String> {
        let mut tracks = self.tracks.clone();
        let first = attach(Arc::make_mut(&mut tracks))?;
        let index = self.attachment_index(lane, &tracks, first);
        self.open_subtitle(lane, tracks, Some(index))
    }

    pub(super) fn reload_subtitle(&mut self, lane: Lane, revision: u64) {
        let sub = &self.captions[lane as usize].state;
        if sub.revision == revision
            && let Some(index) = sub.track
            && self.tracks.subtitles[index].external.is_some()
        {
            self.select_subtitle(lane, Some(index));
        }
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

    pub(super) fn restore_subtitles(&mut self, saved: &crate::playback::Retry) {
        // Report after both attempts so a successful second lane cannot
        // clear the first lane's error.
        let mut errors = Vec::new();
        for lane in [Lane::Primary, Lane::Secondary] {
            self.set_timing(lane, saved.timings[lane as usize]);
            if let Some(index) = saved.subtitle(lane, &self.tracks)
                && let Err(error) = self.open_subtitle(lane, self.tracks.clone(), Some(index))
            {
                let label = match lane {
                    Lane::Primary => "Primary",
                    Lane::Secondary => "Secondary",
                };
                errors.push(format!("{label} subtitles: {error}"));
            }
        }
        if !errors.is_empty() {
            self.report(errors.join("\n"));
        }
    }

    pub(super) fn select_subtitle(&mut self, lane: Lane, index: Option<usize>) {
        if let Err(error) = self.open_subtitle(lane, self.tracks.clone(), index) {
            self.report(error);
        }
    }

    pub(super) fn cycle_subtitle(&mut self, lane: Lane) {
        let first = self.captions[lane as usize]
            .state
            .track
            .map_or(0, |i| i + 1);
        self.try_lane(lane, first..self.tracks.subtitles.len());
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
                    tracks.movie_fonts(self.source),
                )
            })
            .transpose()?;
        if self.video.is_none()
            && let Some(captions) = &mut captions
        {
            captions.styled = None;
        }
        // Sample a replacement before publishing it. A transient file error
        // during editing must not discard the live decoder or flash a blank cue.
        let mut replacement = reader.replacement(index, captions);
        if let Some(i) = index
            && reader.state.track == index
            && tracks.subtitles[i].external.is_some()
        {
            let size = self.displayed.map(|f| f.transform(self.geometry).size);
            replacement.sample(self.position, size, lane_style(self.caption_style, lane))?;
        }
        if index == reader.state.track {
            replacement.watch = reader.watch.take();
            if let Some(watch) = &mut replacement.watch {
                watch.deadline = None;
            }
        }
        let warning = if replacement.watch.is_none() {
            self.subtitle_events
                .as_ref()
                .and_then(|sender| replacement.enable_watch(&tracks, sender))
        } else {
            None
        };
        self.tracks = tracks;
        *reader = replacement;
        self.publish_track(lane, warning);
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
            s.error = error;
        });
    }

    // Capture, PiP and the main window see both cues at the same video time.
    pub(super) fn publish_picture(&mut self, picture: Option<Picture>) {
        let warm = picture.is_some()
            && self.geometry.adaptive_fields
            && (!self.playing || self.video_stats.rendered == 1);
        self.publish_layers(picture, false);
        if warm
            && self.raw_is_displayed
            && let Some(frame) = self.displayed
            && let Some(Decoder::Buffered(video)) = &self.video
        {
            video.warm_fields(frame, self.geometry);
            self.wall = Instant::now();
        }
    }

    pub(super) fn swap_subtitles(&mut self) {
        if self
            .captions
            .iter()
            .all(|reader| reader.state.track.is_some())
        {
            self.captions.swap(0, 1);
            // Refresh lane-dependent styling and publish both tracks together
            // even when paused in a gap with no visible subtitle.
            self.publish_layers(None, true);
        }
    }

    fn publish_layers(&mut self, picture: Option<Picture>, mut changed: bool) {
        let size = self.displayed.map(|f| f.transform(self.geometry).size);
        for lane in [Lane::Primary, Lane::Secondary] {
            let style = lane_style(self.caption_style, lane);
            match self.captions[lane as usize].sample(self.position, size, style) {
                Ok(update) => changed |= update,
                Err(error) => self.disable_captions(lane, error),
            }
        }
        if picture.is_none() && !changed {
            return;
        }
        crate::playback::publish_event(self.updates, |events| {
            let s = &mut events.snapshot;
            if let Some(picture) = picture {
                // Never expose new pixels with the old stream metadata.
                if s.tracks.video_index != self.tracks.video_index {
                    events.update.angle_changed = true;
                    s.tracks = self.tracks.clone();
                    s.error = None;
                }
                #[cfg(target_os = "macos")]
                {
                    s.videotoolbox = matches!(&self.video, Some(super::Decoder::Buffered(video)) if video.is_videotoolbox());
                }
                s.frame = Some(picture);
                s.video_stats = self.video_stats;
                s.position = self.position;
                if s.geometry != self.geometry {
                    s.geometry = self.geometry;
                    events.update.geometry_changed = true;
                }
            }
            if changed {
                s.primary = self.captions[Lane::Primary as usize].state.clone();
                s.secondary = self.captions[Lane::Secondary as usize].state.clone();
            }
        });
    }

    fn disable_captions(&mut self, lane: Lane, error: String) {
        let reader = &mut self.captions[lane as usize];
        *reader = reader.replacement(None, None);
        self.publish_track(lane, Some(error));
    }
}
