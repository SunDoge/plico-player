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
            None,
            index,
            self.render_context.clone(),
            #[cfg(target_os = "linux")]
            remote,
            #[cfg(target_os = "macos")]
            self.hardware_decode,
        )?;
        let target = if self.duration == Some(self.position) {
            self.position.saturating_sub(Duration::from_micros(1))
        } else {
            self.position
        };
        let prepared = prepare_picture(&mut next, target, self.geometry)?;
        #[cfg(target_os = "linux")]
        if let Some(Decoder::Vulkan(old)) = &self.video {
            old.release();
        }
        self.video = Some(next);
        Arc::make_mut(&mut self.tracks).video_index = Some(index);
        self.present_angle(prepared);
        Ok(())
    }

    pub(super) fn present_angle(&mut self, (frame, picture): (VideoFrame, Picture)) {
        self.pending = frame.following();
        self.displayed = Some(frame);
        self.preview = false;
        self.eof = false;
        self.raw_is_displayed = true;
        self.video_stats = VideoStats {
            rendered: 1,
            ..Default::default()
        };
        self.publish_picture(Some(picture));
    }
}

// Restoring an angle has no active decoder to protect. Open the default
// stream only if we cannot produce a picture from the requested stream.
pub(super) fn open_initial(
    tracks: &mut Tracks,
    choice: Option<&crate::playback::VideoChoice>,
    position: Duration,
    geometry: VideoSettings,
    updates: &Mutex<Events>,
    open: &mut dyn FnMut(i32) -> Result<Decoder, String>,
) -> Result<(Decoder, Option<(VideoFrame, Picture)>), String> {
    let default = tracks.video_index.unwrap_or(-1);
    if let Some(choice) = choice {
        if let Some(index) = choice.resolve(tracks) {
            if index == default {
                return open(default).map(|decoder| (decoder, None));
            }
            if let Ok(mut decoder) = open(index)
                && let Ok(picture) = prepare_picture(&mut decoder, position, geometry)
            {
                tracks.video_index = Some(index);
                return Ok((decoder, Some(picture)));
            }
        }
        super::super::publish_event(updates, |events| {
            events.update.feedback = Some(super::super::Feedback::AngleUnavailable);
        });
    }
    open(default).map(|decoder| (decoder, None))
}

fn prepare_picture(
    video: &mut Decoder,
    target: Duration,
    geometry: VideoSettings,
) -> Result<(VideoFrame, Picture), String> {
    let result = decode_picture(video, target, geometry);
    #[cfg(target_os = "linux")]
    if result.is_err()
        && let Decoder::Vulkan(remote) = video
    {
        remote.release();
    }
    result
}

fn decode_picture(
    video: &mut Decoder,
    target: Duration,
    geometry: VideoSettings,
) -> Result<(VideoFrame, Picture), String> {
    if !target.is_zero() {
        video.seek(target)?;
    }
    while let Some(frame) = video.next()? {
        if video.holds_at(frame, target)? {
            let frame = frame.at(geometry.deinterlace, target);
            return Ok((frame, video.render(&frame, geometry)?));
        }
    }
    Err("No video frame at this position on the selected track".into())
}

#[test]
#[ignore = "tools/test-angles.sh supplies four video streams"]
fn video_angle_restore_consumes_probe_without_reopening_or_decoding_default() {
    use crate::playback::VideoChoice;
    use std::ffi::CString;
    let path = CString::new(std::env::var("PLICO_TEST_ANGLES").unwrap()).unwrap();
    let probe = ffmpeg::Input::open(&path).unwrap();
    let mut tracks = probe.tracks();
    let default = tracks.video_index.replace(1);
    let choice = VideoChoice::capture(&tracks).unwrap();
    tracks.video_index = default;
    let mut probed = Some(probe);
    let mut opened = Vec::new();
    let (_, picture) = open_initial(
        &mut tracks,
        Some(&choice),
        Duration::from_secs(4),
        Default::default(),
        &Mutex::new(Events::default()),
        &mut |index| {
            opened.push(index);
            Decoder::open(
                c"",
                probed.take(),
                index,
                Default::default(),
                #[cfg(target_os = "linux")]
                None,
                #[cfg(target_os = "macos")]
                false,
            )
        },
    )
    .unwrap();
    assert_eq!(opened, [1]);
    let Some((_, Picture::Bitmap(image))) = picture else {
        panic!("expected a software frame")
    };
    assert_eq!(image.dimensions()[0], 480);
}
