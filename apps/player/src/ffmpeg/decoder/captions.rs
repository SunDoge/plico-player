mod bitmap;
mod encoding;
mod fonts;
mod matroska;
mod script;
pub(crate) use script::AssScript;

pub(crate) struct Indexed {
    pub cues: Vec<Cue>,
    pub script: Option<AssScript>,
}

use super::*;
use crate::subtitles::Charset;
use std::sync::Arc;

const PREROLL: Duration = Duration::from_secs(10);

pub(super) fn local_path(path: &CStr) -> Option<&std::path::Path> {
    #[cfg(unix)]
    let path = <std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(path.to_bytes());
    #[cfg(not(unix))]
    let path = path.to_str().ok()?;
    Some(std::path::Path::new(path))
}

pub(crate) struct Cue {
    pub start: Duration,
    pub end: Duration,
    pub text: Arc<str>,
    pub picture: bool,
}

pub(crate) struct MovieFonts<'a> {
    path: &'a CStr,
    read_attachments: bool,
}

impl Tracks {
    pub(crate) fn movie_fonts<'a>(&self, source: Source<'a>) -> Option<MovieFonts<'a>> {
        (source.io.is_none() && self.has_video).then_some(MovieFonts {
            path: source.path,
            read_attachments: self.has_font_attachments,
        })
    }
}

pub(crate) struct Captions {
    stream: Decoder,
    external: bool,
    pub(crate) styled: Option<crate::ass::Renderer>,
    pub(crate) bitmap: Option<bitmap::Timeline>,
    cues: Vec<Cue>,
    // Reuse joined overlapping dialogue until a cue starts, ends or is decoded.
    joined: Option<(std::ops::Range<Duration>, Arc<str>)>,
    // Standalone ASS packets arrive in start order. Keep only events extending
    // the furthest known end, so a seek can find the first possible overlap.
    ass_ranges: Vec<(Duration, Duration)>,
    long_cues: matroska::Index,
    probes: Vec<Duration>,
    probe: usize,
    resume: Duration,
    through: Duration,
    eof: bool,
}

impl Captions {
    pub(crate) fn open(
        source: Source<'_>,
        index: i32,
        charset: Charset,
        position: Duration,
        movie: Option<MovieFonts<'_>>,
    ) -> Result<Self, String> {
        let mut captions = Self::new(source, index, charset, false, movie)?;
        if position > Duration::from_secs(10) {
            captions.seek(position)?;
        }
        Ok(captions)
    }

    fn new(
        source: Source<'_>,
        index: i32,
        charset: Charset,
        indexing: bool,
        movie: Option<MovieFonts<'_>>,
    ) -> Result<Self, String> {
        let path = source.path;
        // External VobSub uses a real stream index within the sidecar.
        let external = index == -1 || source.is_vobsub();
        let decoder = if indexing && source.io.is_some() {
            Decoder::auxiliary_input(source)?
        } else {
            encoding::input(source, index, charset)?
        };
        let mut stream = decoder
            .decode(AVMEDIA_TYPE_SUBTITLE, index, |_| Ok(()))?
            .ok_or("Subtitle track not found")?;
        let styled = if indexing {
            None
        } else {
            ass_renderer(&stream, movie, external)?
        };
        // SAFETY: decode returned an open context.
        let codec = unsafe { (*stream.codec).codec_id };
        let pgs = codec == AV_CODEC_ID_HDMV_PGS_SUBTITLE;
        let picture = pgs || codec == AV_CODEC_ID_DVD_SUBTITLE;
        if picture && external {
            stream.origin = 0;
        }
        let long_cues = if !indexing && !external && source.io.is_none() && !picture {
            matroska::Index::load(path, stream.origin).unwrap_or_default()
        } else {
            matroska::Index::default()
        };
        Ok(Self {
            long_cues,
            probes: Vec::new(),
            probe: 0,
            resume: Duration::ZERO,
            styled,
            bitmap: picture
                .then(|| bitmap::Timeline::new((pgs && index == -1).then(|| path.to_owned()))),
            stream,
            external,
            cues: Vec::new(),
            joined: None,
            ass_ranges: Vec::new(),
            through: Duration::ZERO,
            eof: false,
        })
    }

    /// Read on an independent worker only on explicit navigation/search.
    /// Skip video/audio packets and avoid allocating libass or bitmap surfaces.
    pub(crate) fn index(
        path: &CStr,
        index: i32,
        charset: Charset,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<Vec<Cue>, String> {
        Self::index_source(Source::local(path), index, charset, cancel).map(|index| index.cues)
    }

    pub(crate) fn index_source(
        source: Source<'_>,
        index: i32,
        charset: Charset,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<Indexed, String> {
        let remote = source.io.is_some();
        let mut reader = Self::new(source, index, charset, true, None)?;
        // SAFETY: this worker exclusively owns its format context.
        unsafe {
            let input = &*reader.stream.input;
            for i in 0..input.nb_streams {
                // Keep network packets flowing through the loop so sparse
                // subtitles don't prevent cancellation and byte accounting.
                if !remote && i as i32 != reader.stream.index {
                    (**input.streams.add(i as usize)).discard = AVDISCARD_ALL;
                }
            }
        }
        let mut script = AssScript::new(&reader.stream);
        let mut bytes = 0usize;
        while !reader.eof {
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                return Err("Subtitle indexing cancelled".into());
            }
            let before = reader.cues.len();
            reader.read_packet(None, &mut script)?;
            if remote {
                // SAFETY: the indexer owns both the demuxer and its AVIO context.
                let input =
                    unsafe { (*reader.stream.input).pb.as_ref() }.ok_or("Missing network input")?;
                if input.bytes_read > 512 * 1024 * 1024 {
                    return Err("Stream exceeded the 512 MiB subtitle scan budget".into());
                }
            }
            for cue in &reader.cues[before..] {
                bytes = bytes.saturating_add(cue.text.len());
            }
            if reader.cues.len() > 100_000 || bytes > 16 * 1024 * 1024 {
                return Err("Subtitle track exceeds the search limit".into());
            }
        }
        reader.cues.sort_by_key(|cue| cue.start);
        Ok(Indexed {
            cues: reader.cues,
            script: script.filter(|s| !s.events.is_empty()),
        })
    }

    pub(crate) fn seek(&mut self, position: Duration) -> Result<(), String> {
        if let Some(bitmap) = &mut self.bitmap {
            if bitmap.can_continue(position) {
                return Ok(());
            }
            bitmap.clear();
            // SUP is a sequence of individual segments. A generic packet
            // seek can skip the palette or object that a display needs.
            if let Some(path) = &bitmap.source {
                self.stream = Decoder::input(path)?
                    .decode(AVMEDIA_TYPE_SUBTITLE, -1, |_| Ok(()))?
                    .ok_or("PGS stream missing")?;
                // SAFETY: decode opened the new context. The sidecar could
                // have been replaced while the video was playing.
                if unsafe { (*self.stream.codec).codec_id } != AV_CODEC_ID_HDMV_PGS_SUBTITLE {
                    return Err("Subtitle format changed".into());
                }
                self.stream.origin = 0;
                self.through = Duration::ZERO;
                self.eof = false;
                return Ok(());
            }
        }
        // A standalone subtitle file has no keyframe before its first cue.
        // Seek to the preceding event, or forward when still in the opening gap.
        let target = if self.reading_ass_sidecar() {
            // Never jump over unindexed events. Continue reading in bounded
            // batches on a first forward seek, including an initial resume.
            let i = self.ass_ranges.partition_point(|&(_, end)| end <= position);
            let Some(&(start, _)) = self.ass_ranges.get(i).or(self.ass_ranges.last()) else {
                return Ok(());
            };
            start.min(position).saturating_sub(Duration::from_millis(1))
        } else if self.external {
            position
        } else {
            position.saturating_sub(PREROLL)
        };
        self.probes.clear();
        self.probe = 0;
        self.resume = target;
        self.probes
            .extend(self.long_cues.overlaps(position, target).take(16));
        self.probes.dedup();
        if self.bitmap.is_some() && !target.is_zero() {
            // Matroska loads its cue table lazily on the first ordinary seek.
            self.reposition(target)?;
            if let Some(at) = bitmap::previous_display(&self.stream, position)
                && at < target
            {
                self.probes.push(at);
                self.start_probe()?;
            }
        } else {
            self.start_probe()?;
        }
        self.cues.clear();
        self.joined = None;
        if let Some(renderer) = &mut self.styled {
            renderer.clear();
        }
        Ok(())
    }

    // Recover only the indexed starts, then jump to the ordinary preroll.
    // A missing or unusable hint must not break the normal seek.
    fn start_probe(&mut self) -> Result<(), String> {
        while let Some(&at) = self.probes.get(self.probe) {
            if self.reposition(at).is_ok() {
                return Ok(());
            }
            self.probes.remove(self.probe);
        }
        self.reposition(self.resume)
    }

    fn reposition(&mut self, target: Duration) -> Result<(), String> {
        let us = i64::try_from(target.as_micros()).map_err(|_| "Subtitle position out of range")?;
        let d = &mut self.stream;
        // SAFETY: This decoder owns a separate input, used only by the worker.
        unsafe {
            let mut ts = us.saturating_add(d.origin);
            let mut index = -1;
            if self.external {
                ts = av_rescale_q(ts, MICROS, d.base);
                index = d.index;
            }
            let result = d.seek_stream(index, ts, AVSEEK_FLAG_BACKWARD as i32);
            if self.external && result < 0 {
                check(d.seek_stream(index, ts, 0))?;
            } else {
                check(result)?;
            }
            avcodec_flush_buffers(d.codec);
        }
        self.through = target;
        self.eof = false;
        Ok(())
    }

    pub(crate) fn gathering_events(&self) -> bool {
        self.reading_ass_sidecar() || !self.probes.is_empty()
    }

    fn reading_ass_sidecar(&self) -> bool {
        self.external && self.styled.is_some()
    }

    pub(crate) fn needs_data(&self, position: Duration) -> bool {
        self.probe < self.probes.len()
            || !self.eof
                && !self.bitmap.as_ref().is_some_and(|b| b.buffered(position))
                && self.through < position.saturating_add(Duration::from_millis(500))
    }

    pub(crate) fn at(&mut self, position: Duration) -> Result<Option<Arc<str>>, String> {
        // A large seek may cross thousands of interleaved audio/video packets.
        // Yield to audio refill and pending transport commands between batches.
        for _ in 0..128 {
            if !self.needs_data(position) {
                break;
            }
            if let Some(&at) = self.probes.get(self.probe)
                && (self.eof || self.through >= at.saturating_add(Duration::from_millis(500)))
            {
                self.probe += 1;
                self.start_probe()?;
                continue;
            }
            self.read_packet(Some(position), &mut None)?;
        }
        if let Some((range, text)) = &self.joined
            && range.contains(&position)
        {
            return Ok(Some(text.clone()));
        }
        self.joined = None;
        self.cues.retain(|cue| cue.end > position);
        let mut active = self.cues.iter().filter(|cue| cue.start <= position);
        let Some(first) = active.next() else {
            return Ok(None);
        };
        if let Some(second) = active.next() {
            let mut text = first.text.to_string();
            for cue in std::iter::once(second).chain(active) {
                text.push('\n');
                text.push_str(&cue.text);
            }
            let until = self
                .cues
                .iter()
                .map(|cue| {
                    if cue.start > position {
                        cue.start
                    } else {
                        cue.end
                    }
                })
                .min()
                .unwrap_or(position);
            let text: Arc<str> = text.into();
            self.joined = Some((position..until, text.clone()));
            return Ok(Some(text));
        }
        Ok(Some(first.text.clone()))
    }

    fn read_packet(
        &mut self,
        position: Option<Duration>,
        script: &mut Option<AssScript>,
    ) -> Result<(), String> {
        let d = &mut self.stream;
        // SAFETY: av_read_frame owns packet contents until unref. Copy all
        // display text before releasing the decoded subtitle and packet.
        unsafe {
            let result = d.read_packet(d.packet);
            if result == PLAYER_EOF {
                self.eof = true;
                return Ok(());
            }
            check(result)?;
            let packet = &*d.packet;
            let stream = &**(*d.input).streams.add(packet.stream_index as usize);
            let pts = if packet.pts == i64::MIN {
                packet.dts
            } else {
                packet.pts
            };
            let us = av_rescale_q(pts, stream.time_base, MICROS).saturating_sub(d.origin);
            let start = Duration::from_micros(us.max(0) as u64);
            if pts != i64::MIN
                && (packet.stream_index == d.index
                    || (*stream.codecpar).codec_type != AVMEDIA_TYPE_SUBTITLE)
            {
                self.through = self.through.max(start);
            }
            if packet.stream_index == d.index
                && self.probes.get(self.probe).map_or_else(
                    || start >= self.resume || !self.probes.contains(&start),
                    |&at| start == at,
                )
                && (pts != i64::MIN || self.bitmap.is_some())
                && packet.size > 0
            {
                let length = av_rescale_q(packet.duration, d.base, MICROS);
                let mut sub = AVSubtitle::default();
                let mut got = 0;
                let rc = avcodec_decode_subtitle2(d.codec, &mut sub, &mut got, d.packet);
                if rc >= 0
                    && got != 0
                    && let Some(bitmap) = &mut self.bitmap
                {
                    let at = if sub.pts == i64::MIN {
                        start
                    } else {
                        Duration::from_micros(sub.pts.saturating_sub(d.origin).max(0) as u64)
                    };
                    let start =
                        at.saturating_add(Duration::from_millis(sub.start_display_time.into()));
                    // DVD display control sequences carry a stop time relative
                    // to the packet timestamp. PGS waits for a replacement.
                    let end = if (*d.codec).codec_id != AV_CODEC_ID_DVD_SUBTITLE {
                        Duration::MAX
                    } else if sub.end_display_time > sub.start_display_time
                        && sub.end_display_time != u32::MAX
                    {
                        at.saturating_add(Duration::from_millis(sub.end_display_time.into()))
                    } else if length > 0 {
                        at.saturating_add(Duration::from_micros(length as u64))
                    } else {
                        Duration::MAX
                    };
                    let result = if let Some(position) = position {
                        bitmap.push(&sub, &*d.codec, start, end, position)
                    } else {
                        if let Some(last) = self.cues.last_mut() {
                            last.end = last.end.min(start);
                        }
                        if sub.num_rects > 0 {
                            self.cues.push(Cue {
                                start,
                                end,
                                text: Arc::from("Picture subtitle"),
                                picture: true,
                            });
                        }
                        Ok(())
                    };
                    avsubtitle_free(&mut sub);
                    av_packet_unref(d.packet);
                    return result;
                } else if rc >= 0 && got != 0 {
                    let end = if length > 0 {
                        Duration::from_micros(length as u64)
                    } else if sub.end_display_time > 0 && sub.end_display_time != u32::MAX {
                        Duration::from_millis(u64::from(sub.end_display_time))
                    } else {
                        Duration::from_secs(4)
                    };
                    for i in 0..sub.num_rects {
                        let rect = &**sub.rects.add(i as usize);
                        let text = if !rect.ass.is_null() {
                            let event = CStr::from_ptr(rect.ass);
                            if let Some(renderer) = &mut self.styled {
                                let offset =
                                    Duration::from_millis(u64::from(sub.start_display_time));
                                let until = start.saturating_add(end);
                                if self.external {
                                    if self.ass_ranges.len() < 100_000
                                        && self
                                            .ass_ranges
                                            .last()
                                            .is_none_or(|&(_, last)| until > last)
                                    {
                                        self.ass_ranges.push((start, until));
                                    }
                                    // Avoid growing the libass track with expired
                                    // dialogue during preroll. Keep its normal pruning.
                                    if position.is_some_and(|at| until <= at) {
                                        continue;
                                    }
                                }
                                renderer.push(
                                    event,
                                    start.saturating_add(offset),
                                    end.saturating_sub(offset),
                                );
                                // Keep dialogue for clipboard access alongside the
                                // visual layer. libass still owns all styled drawing.
                            }
                            if let Some(ass) = script.as_mut() {
                                let offset = Duration::from_millis(sub.start_display_time.into());
                                if ass
                                    .push(
                                        event,
                                        start.saturating_add(offset),
                                        start.saturating_add(end),
                                    )
                                    .is_none()
                                {
                                    *script = None;
                                }
                            }
                            plain_ass(
                                &event.to_string_lossy(),
                                matches!((*d.codec).codec_id, AV_CODEC_ID_ASS | AV_CODEC_ID_SSA),
                            )
                        } else if !rect.text.is_null() {
                            CStr::from_ptr(rect.text).to_string_lossy().into_owned()
                        } else {
                            continue;
                        };
                        if !text.trim().is_empty() {
                            self.joined = None;
                            self.cues.push(Cue {
                                start: start.saturating_add(Duration::from_millis(u64::from(
                                    sub.start_display_time,
                                ))),
                                end: start.saturating_add(end),
                                text: text.into(),
                                picture: false,
                            });
                        }
                    }
                    avsubtitle_free(&mut sub);
                }
            }
            av_packet_unref(d.packet);
        }
        Ok(())
    }
}

fn ass_renderer(
    stream: &Decoder,
    movie: Option<MovieFonts<'_>>,
    external: bool,
) -> Result<Option<crate::ass::Renderer>, String> {
    // SAFETY: Header and attachment bytes are borrowed from the open decoder.
    // Only a bounded number of font bytes are copied into the private library.
    unsafe {
        let codec = &*stream.codec;
        if !matches!(codec.codec_id, AV_CODEC_ID_ASS | AV_CODEC_ID_SSA) {
            return Ok(None);
        }
        if codec.subtitle_header.is_null() || codec.subtitle_header_size <= 0 {
            return Ok(None);
        }
        let header =
            std::slice::from_raw_parts(codec.subtitle_header, codec.subtitle_header_size as usize);
        // An external ASS decoder sees only the subtitle file. Prefer the
        // movie's fonts when available, but keep playing if it moved on disk.
        let container = movie
            .as_ref()
            .filter(|m| external && m.read_attachments)
            .and_then(|m| Decoder::font_attachments(m.path).ok());
        let input = &*container.as_ref().unwrap_or(stream).input;
        let fonts = (0..input.nb_streams).filter_map(|i| {
            let par = &*(*(*input.streams.add(i as usize))).codecpar;
            if !matches!(par.codec_id, AV_CODEC_ID_TTF | AV_CODEC_ID_OTF)
                || par.extradata.is_null()
                || par.extradata_size <= 0
            {
                return None;
            }
            Some(std::slice::from_raw_parts(
                par.extradata,
                par.extradata_size as usize,
            ))
        });
        crate::ass::Renderer::new(header, fonts::for_track(fonts, movie.map(|m| m.path))).map(Some)
    }
}

// FFmpeg emits ASS event fields even for SubRip and mov_text. Keep commas
// in the last field and render dialogue as plain text.
fn plain_ass(event: &str, styled: bool) -> String {
    let text = event.splitn(9, ',').nth(8).unwrap_or(event);
    let mut out = String::new();
    let mut drawing = false;
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '{' if styled || chars.as_str().starts_with('\\') => {
                // Only numeric p tags switch to vector drawing, not pos or pbo.
                let Some((tags, rest)) = chars.as_str().split_once('}') else {
                    break;
                };
                chars = rest.chars();
                for tag in tags.split('\\') {
                    if let Some(mode) = tag
                        .strip_prefix('p')
                        .and_then(|v| v.trim().parse::<u32>().ok())
                    {
                        drawing = mode != 0;
                    }
                }
            }
            _ if drawing => {}
            '\\' if chars.as_str().starts_with(['N', 'n', 'h']) => {
                out.push(if chars.next() == Some('h') { ' ' } else { '\n' });
            }
            _ => out.push(c),
        }
    }
    out
}

#[test]
fn ass_plain_text_preserves_commas_and_breaks() {
    assert_eq!(plain_ass("literal {braces}", false), "literal {braces}");
    assert_eq!(
        plain_ass(
            r"{comment}{\pos(5,6)}字幕{\p1}m 1 1 l 9 9{\p0\i1} text",
            true
        ),
        "字幕 text"
    );
    assert_eq!(
        plain_ass(r"0,0,Default,,0,0,0,,{\i1}Hello, world!\N你好", true),
        "Hello, world!\n你好"
    );
}
