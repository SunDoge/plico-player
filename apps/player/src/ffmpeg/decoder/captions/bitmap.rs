use super::*;
use crate::subtitles::{Layer, Run};
use std::ffi::CString;

type Display = Option<Arc<Layer>>;

pub(crate) struct Timeline {
    pub(super) source: Option<CString>,
    current: Display,
    current_since: Duration,
    next: Option<(Duration, Display)>,
}

impl Timeline {
    pub(super) fn new(source: Option<CString>) -> Self {
        Self {
            source,
            current: None,
            current_since: Duration::ZERO,
            next: None,
        }
    }

    pub(super) fn clear(&mut self) {
        self.current = None;
        self.current_since = Duration::ZERO;
        self.next = None;
    }

    pub(super) fn can_continue(&self, time: Duration) -> bool {
        self.source.is_some() && time >= self.current_since
    }

    pub(super) fn buffered(&self, at: Duration) -> bool {
        self.next.as_ref().is_some_and(|(start, _)| *start > at)
    }

    pub(crate) fn at(&mut self, time: Duration) -> Display {
        if !self.buffered(time)
            && let Some((since, layer)) = self.next.take()
        {
            self.current_since = since;
            self.current = layer;
        }
        self.current.clone()
    }

    // SAFETY: sub is a live subtitle returned by FFmpeg's PGS decoder.
    pub(super) unsafe fn push(
        &mut self,
        sub: &AVSubtitle,
        codec: &AVCodecContext,
        start: Duration,
        position: Duration,
    ) -> Result<(), String> {
        let at = start.saturating_add(Duration::from_millis(sub.start_display_time.into()));
        let mut runs = Vec::new();
        let mut budget = 16_777_216usize;
        for i in 0..sub.num_rects {
            // SAFETY: the decoder owns num_rects pointers until avsubtitle_free.
            let rect = unsafe { &**sub.rects.add(i as usize) };
            if rect.w <= 0 || rect.h <= 0 {
                continue;
            }
            if rect.type_ != SUBTITLE_BITMAP
                || rect.nb_colors != 256
                || rect.data[0].is_null()
                || rect.data[1].is_null()
                || rect.linesize[0] != rect.w
                || rect.x < 0
                || rect.y < 0
                || rect.x.saturating_add(rect.w) > codec.width
                || rect.y.saturating_add(rect.h) > codec.height
            {
                return Err("Invalid PGS subtitle rectangle".into());
            }
            let count = (rect.w as usize).saturating_mul(rect.h as usize);
            budget = budget
                .checked_sub(count)
                .ok_or("PGS subtitle exceeds pixel limit")?;
            // SAFETY: PGS supplies packed indices and a native ARGB palette.
            let indices = unsafe { std::slice::from_raw_parts(rect.data[0], count) };
            let palette =
                unsafe { std::slice::from_raw_parts(rect.data[1].cast::<[u8; 4]>(), 256) };
            let mut pixels = Vec::with_capacity(count * 4);
            for &index in indices {
                let [a, r, g, b] = u32::from_ne_bytes(palette[index as usize]).to_be_bytes();
                pixels.extend_from_slice(&[r, g, b, a]);
            }
            runs.push(Run {
                offset: [rect.x, rect.y],
                bitmap: plico::Bitmap::from_rgba(rect.w as u32, rect.h as u32, pixels)
                    .map_err(|e| e.to_string())?,
            });
        }
        // Empty display sets clear the preceding composition. There is no
        // implicit timeout. Keep at most one future composition in memory.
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
            self.current = layer;
        } else {
            self.next = Some((at, layer));
        }
        Ok(())
    }
}

#[test]
#[ignore = "run tools/test-pgs.sh"]
fn pgs_subtitles() {
    use crate::playback::{Playback, Start, State};
    let root = std::path::PathBuf::from(std::env::var_os("PLICO_TEST_PGS").unwrap());
    for (file, index) in [("sidecar.sup", -1), ("embedded.mkv", 1)] {
        let path = CString::new(root.join(file).as_os_str().as_encoded_bytes()).unwrap();
        let cues = Captions::index(&path, index, None, &Default::default()).unwrap();
        assert_eq!(cues.len(), 1);
        assert_eq!((cues[0].start.as_secs(), cues[0].end.as_secs()), (1, 7));
    }
    for file in ["sidecar.mp4", "embedded.mkv"] {
        let player = Playback::open(
            &root.join(file),
            Start {
                #[cfg(target_os = "linux")]
                hardware_decode: true,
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
        if file == "embedded.mkv" {
            player.subtitle(crate::subtitles::Lane::Primary, Some(0));
        }
        let wait = |secs, delay, enabled, visible| {
            let start = std::time::Instant::now();
            loop {
                let s = player.snapshot();
                assert_ne!(s.state, State::Failed, "{:?}", s.error);
                if s.state == State::Paused
                    && s.position.as_secs() == secs
                    && s.primary.delay_ms == delay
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
                    s.primary.delay_ms,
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
        assert!(
            pixels
                .iter()
                .any(|p| p[3] == 128 && p[0] > 220 && p[1] < 40 && p[2] < 40)
        );
        assert!(
            pixels
                .iter()
                .any(|p| p[3] == 255 && p[0] > 240 && p[1] > 240 && p[2] > 240)
        );
        player.adjust_delay(crate::subtitles::Lane::Primary, Some(1500));
        wait(2, 1500, true, false);
        player.adjust_delay(crate::subtitles::Lane::Primary, None);
        wait(2, 0, true, true);
        for (secs, visible) in [(6, true), (8, false), (2, true), (0, false), (6, true)] {
            player.seek(Duration::from_secs(secs));
            wait(secs, 0, true, visible);
        }
        player.subtitle(crate::subtitles::Lane::Primary, None);
        wait(6, 0, false, false);
        player.stop().join().unwrap();
    }
}
