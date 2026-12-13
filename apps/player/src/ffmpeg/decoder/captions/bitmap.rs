use super::*;
use crate::subtitles::{Layer, Run};
use std::ffi::CString;

// PGS events have no intrinsic duration. Both a composition and an explicit
// clear replace the previous display. Query only this stream's index, never
// the nearest video keyframe or a different subtitle language.
pub(super) fn previous_display(stream: &Decoder, position: Duration) -> Option<Duration> {
    if stream.network.is_some() {
        return None;
    }
    let us = i64::try_from(position.as_micros())
        .ok()?
        .checked_add(stream.origin)?;
    // SAFETY: The open decoder exclusively owns this AVFormatContext. Its
    // selected stream exists and the index timestamp is copied before any
    // further demuxer calls can invalidate the borrowed entry.
    unsafe {
        let input = &*stream.input;
        if CStr::from_ptr((*input.iformat).name)
            .to_bytes()
            .split(|b| *b == b',')
            .all(|format| format != b"matroska")
        {
            return None;
        }
        let track = *input.streams.add(stream.index as usize);
        let timestamp = avformat_index_get_entry_from_timestamp(
            track,
            av_rescale_q(us, MICROS, stream.base),
            AVSEEK_FLAG_BACKWARD as i32,
        )
        .as_ref()?
        .timestamp;
        let at = av_rescale_q(timestamp, stream.base, MICROS).checked_sub(stream.origin)?;
        Some(Duration::from_micros(at.max(0) as u64))
    }
}

type Display = Option<Arc<Layer>>;

pub(crate) struct Timeline {
    pub(super) source: Option<CString>,
    current: Display,
    current_since: Duration,
    current_until: Duration,
    next: Option<(Duration, Duration, Display)>,
}

impl Timeline {
    pub(super) fn new(source: Option<CString>) -> Self {
        Self {
            source,
            current: None,
            current_since: Duration::ZERO,
            current_until: Duration::MAX,
            next: None,
        }
    }

    pub(super) fn clear(&mut self) {
        self.current = None;
        self.current_since = Duration::ZERO;
        self.current_until = Duration::MAX;
        self.next = None;
    }

    pub(super) fn can_continue(&self, time: Duration) -> bool {
        self.source.is_some() && time >= self.current_since
    }

    pub(super) fn buffered(&self, at: Duration) -> bool {
        self.next.as_ref().is_some_and(|(start, _, _)| *start > at)
    }

    pub(crate) fn at(&mut self, time: Duration) -> Display {
        if !self.buffered(time)
            && let Some((since, until, layer)) = self.next.take()
        {
            self.current_since = since;
            self.current_until = until;
            self.current = layer;
        }
        if time >= self.current_until {
            return None;
        }
        self.current.clone()
    }

    // SAFETY: sub is a live subtitle returned by FFmpeg's PGS or DVD decoder.
    pub(super) unsafe fn push(
        &mut self,
        sub: &AVSubtitle,
        codec: &AVCodecContext,
        at: Duration,
        end: Duration,
        position: Duration,
    ) -> Result<(), String> {
        let mut runs = Vec::new();
        let mut budget = 16_777_216usize;
        for i in 0..sub.num_rects {
            // SAFETY: the decoder owns num_rects pointers until avsubtitle_free.
            let rect = unsafe { &**sub.rects.add(i as usize) };
            if rect.w <= 0 || rect.h <= 0 {
                continue;
            }
            if rect.type_ != SUBTITLE_BITMAP
                || !(1..=256).contains(&rect.nb_colors)
                || rect.data[0].is_null()
                || rect.data[1].is_null()
                || rect.linesize[0] < rect.w
                || rect.x < 0
                || rect.y < 0
                || rect.x.saturating_add(rect.w) > codec.width
                || rect.y.saturating_add(rect.h) > codec.height
            {
                return Err("Invalid bitmap subtitle rectangle".into());
            }
            let count = (rect.w as usize).saturating_mul(rect.h as usize);
            budget = budget
                .checked_sub(count)
                .ok_or("Bitmap subtitle exceeds pixel limit")?;
            // SAFETY: FFmpeg supplies a native ARGB palette and one byte
            // per pixel. A cropped DVD rectangle can have padding between rows.
            let palette = unsafe {
                std::slice::from_raw_parts(rect.data[1].cast::<[u8; 4]>(), rect.nb_colors as usize)
            };
            let mut pixels = Vec::with_capacity(count * 4);
            for row in 0..rect.h as usize {
                let indices = unsafe {
                    std::slice::from_raw_parts(
                        rect.data[0].add(row * rect.linesize[0] as usize),
                        rect.w as usize,
                    )
                };
                for &index in indices {
                    let entry = palette
                        .get(index as usize)
                        .ok_or("Invalid subtitle palette index")?;
                    let [a, r, g, b] = u32::from_ne_bytes(*entry).to_be_bytes();
                    pixels.extend_from_slice(&[r, g, b, a]);
                }
            }
            runs.push(Run {
                offset: [rect.x, rect.y],
                bitmap: plico::Bitmap::from_rgba(rect.w as u32, rect.h as u32, pixels)
                    .map_err(|e| e.to_string())?,
            });
        }
        // Empty display sets clear the preceding composition. DVD can also
        // expire before the next composition. Keep at most one future composition in memory.
        let layer = (!runs.is_empty()).then(|| {
            Arc::new(Layer {
                size: [codec.width as u32, codec.height as u32],
                runs,
                bitmap_layout: true,
            })
        });
        self.at(position);
        if at <= position {
            self.current_since = at;
            self.current_until = end;
            self.current = layer;
        } else {
            self.next = Some((at, end, layer));
        }
        Ok(())
    }
}

#[test]
#[ignore = "run tools/test-pgs.sh"]
fn pgs_subtitles() {
    use crate::playback::{Playback, Start, State};
    let root = std::path::PathBuf::from(std::env::var_os("PLICO_TEST_PGS").unwrap());
    for (file, index) in [
        ("sidecar.sup", -1),
        ("embedded.mkv", 1),
        ("dvd.mkv", 1),
        ("external.idx", -1),
    ] {
        let path = CString::new(root.join(file).as_os_str().as_encoded_bytes()).unwrap();
        let cues = Captions::index(&path, index, None, &Default::default()).unwrap();
        assert_eq!(cues.len(), 1);
        assert_eq!(cues[0].start, Duration::from_secs(1), "{file}");
        assert!(
            cues[0].end.abs_diff(Duration::from_secs(37)) <= Duration::from_millis(12),
            "{file}: {:?}",
            cues[0].end
        );
    }
    // A single DVD packet must expire even at EOF, without a seek, a
    // second packet, or a PGS-style explicit clear. Check the exact boundary.
    let path = CString::new(root.join("external.idx").as_os_str().as_encoded_bytes()).unwrap();
    let end = Captions::index(&path, -1, None, &Default::default()).unwrap()[0].end;
    let mut reader = Captions::open(Source::local(&path), -1, None, Duration::ZERO, None).unwrap();
    for (at, visible) in [
        (Duration::ZERO, false),
        (Duration::from_secs(1), true),
        (end - Duration::from_millis(1), true),
        (end, false),
    ] {
        while reader.needs_data(at) {
            reader.at(at).unwrap();
        }
        assert_eq!(
            reader.bitmap.as_mut().unwrap().at(at).is_some(),
            visible,
            "{at:?}"
        );
    }
    for file in ["sidecar.mp4", "embedded.mkv", "dvd.mkv", "external.mp4"] {
        let dvd = matches!(file, "dvd.mkv" | "external.mp4");
        let player = Playback::open(
            &root.join(file),
            Start {
                #[cfg(any(target_os = "linux", target_os = "macos"))]
                hardware_decode: true,
                #[cfg(any(target_os = "linux", target_os = "macos"))]
                keep_awake: Default::default(),
                web_title: None,
                web_audio: None,
                geometry: Default::default(),
                angle: None,
                caption_setup: Default::default(),
                soundtracks: None,
                attachments: Vec::new(),
                retry: None,
                output: None,
                render_context: Default::default(),
                mix: Default::default(),
                equalizer: Default::default(),
                languages: Default::default(),
                auto_subtitles: true,
                gain: 0.,
                speed: Default::default(),
                position: Duration::from_secs(2),
                paused: true,
            },
            None,
            #[cfg(target_os = "linux")]
            None,
        )
        .unwrap();
        if file.ends_with(".mkv") {
            player.subtitle(crate::subtitles::Lane::Primary, Some(0));
        }
        let wait = |secs, delay, enabled, visible| {
            let start = std::time::Instant::now();
            loop {
                let s = player.snapshot();
                assert_ne!(s.state, State::Failed, "{:?}", s.error);
                if s.state == State::Paused
                    && s.position.as_secs() == secs
                    && s.primary.timing.delay_ms == delay
                    && s.primary.track.is_some() == enabled
                    && s.primary.styled.is_some() == visible
                {
                    return s.primary.styled;
                }
                assert!(
                    start.elapsed() < Duration::from_secs(5),
                    "{file} at {:?}, track {:?}, visible {}, delay {}, error {:?}, expected {secs} {visible}",
                    s.position,
                    s.primary.track,
                    s.primary.styled.is_some(),
                    s.primary.timing.delay_ms,
                    s.error
                );
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        let layer = wait(2, 0, true, true).unwrap();
        assert_eq!(layer.size, [640, 360]);
        let run = &layer.runs[0];
        assert_eq!(run.offset, [269, 268]);
        assert_eq!(run.bitmap.dimensions(), [102, 42]);
        let pixels = run.bitmap.pixels().as_chunks::<4>().0;
        assert!(pixels.iter().any(|p| p[3] == 0));
        assert!(pixels.iter().any(|p| (if dvd {
            (120..=145).contains(&p[3])
        } else {
            p[3] == 128
        }) && p[0] > 220
            && p[1] < 40
            && p[2] < 40));
        assert!(
            pixels
                .iter()
                .any(|p| p[3] == 255 && p[0] > 240 && p[1] > 240 && p[2] > 240)
        );
        player.adjust_delay(crate::subtitles::Lane::Primary, Some(1500));
        wait(2, 1500, true, false);
        player.adjust_delay(crate::subtitles::Lane::Primary, None);
        wait(2, 0, true, true);
        for (secs, visible) in [
            (6, true),
            (30, true),
            (39, false),
            (30, true),
            (0, false),
            (6, true),
        ] {
            player.seek(Duration::from_secs(secs));
            wait(secs, 0, true, visible);
        }
        player.subtitle(crate::subtitles::Lane::Primary, None);
        wait(6, 0, false, false);
        player.stop().join().unwrap();
    }
}

#[test]
#[ignore = "run tools/test-pgs.sh"]
fn pgs_subtitles_resume_the_selected_display_and_respect_clear() {
    let root = std::path::PathBuf::from(std::env::var_os("PLICO_TEST_PGS").unwrap());
    let path = CString::new(root.join("languages.mkv").as_os_str().as_encoded_bytes()).unwrap();
    for index in [1, 2] {
        let offset = if index == 1 { 0 } else { 5 };
        let mut reader = Captions::open(
            Source::local(&path),
            index,
            None,
            Duration::from_secs(39),
            None,
        )
        .unwrap();
        for (step, secs) in [39, 49, 30, 37, 42, 1, 0, 39].into_iter().enumerate() {
            let at = Duration::from_secs(secs);
            if step > 0 {
                reader.seek(at).unwrap();
            }
            for _ in 0..32 {
                reader.at(at).unwrap();
                if !reader.needs_data(at) {
                    break;
                }
            }
            assert!(!reader.needs_data(at));
            let displayed = reader.bitmap.as_mut().unwrap().at(at);
            assert_eq!(
                displayed.is_some(),
                (1 + offset..37 + offset).contains(&secs),
                "track {index} at {secs}"
            );
        }
    }
}
