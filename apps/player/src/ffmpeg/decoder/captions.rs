mod bitmap;
mod encoding;
use super::*;
use crate::subtitles::Charset;
use std::sync::Arc;

pub(crate) struct Cue {
    pub start: Duration,
    pub end: Duration,
    pub text: Arc<str>,
    pub picture: bool,
}

pub(crate) struct Captions {
    stream: Decoder,
    external: bool,
    pub(crate) styled: Option<crate::ass::Renderer>,
    pub(crate) bitmap: Option<bitmap::Timeline>,
    cues: Vec<Cue>,
    through: Duration,
    eof: bool,
}

impl Captions {
    pub(crate) fn open(
        source: Source<'_>,
        index: i32,
        charset: Charset,
        position: Duration,
    ) -> Result<Self, String> {
        let mut captions = Self::new(source, index, charset, false)?;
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
    ) -> Result<Self, String> {
        let path = source.path;
        let mut stream = encoding::input(source, index, charset)?
            .decode(AVMEDIA_TYPE_SUBTITLE, index, |_| Ok(()))?
            .ok_or("Subtitle track not found")?;
        let styled = if indexing {
            None
        } else {
            ass_renderer(&stream)?
        };
        // SAFETY: decode returned an open context.
        let pgs = unsafe { (*stream.codec).codec_id == AV_CODEC_ID_HDMV_PGS_SUBTITLE };
        if pgs && index == -1 {
            stream.origin = 0;
        }
        Ok(Self {
            styled,
            bitmap: pgs.then(|| bitmap::Timeline::new((index == -1).then(|| path.to_owned()))),
            stream,
            external: index == -1,
            cues: Vec::new(),
            through: Duration::ZERO,
            eof: false,
        })
    }

    /// Read on an independent worker only on explicit navigation/search.
    /// Skip video/audio packets and avoid allocating libass or PGS surfaces.
    pub(crate) fn index(
        path: &CStr,
        index: i32,
        charset: Charset,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<Vec<Cue>, String> {
        let mut reader = Self::new(Source::local(path), index, charset, true)?;
        // SAFETY: this worker exclusively owns its format context.
        unsafe {
            let input = &*reader.stream.input;
            for i in 0..input.nb_streams {
                if i as i32 != reader.stream.index {
                    (**input.streams.add(i as usize)).discard = AVDISCARD_ALL;
                }
            }
        }
        let mut bytes = 0usize;
        while !reader.eof {
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                return Err("Subtitle indexing cancelled".into());
            }
            let before = reader.cues.len();
            reader.read_packet(None)?;
            for cue in &reader.cues[before..] {
                bytes = bytes.saturating_add(cue.text.len());
            }
            if reader.cues.len() > 100_000 || bytes > 16 * 1024 * 1024 {
                return Err("Subtitle track exceeds the search limit".into());
            }
        }
        reader.cues.sort_by_key(|cue| cue.start);
        Ok(reader.cues)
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
        let target = if self.external && self.styled.is_none() {
            position
        } else {
            position.saturating_sub(Duration::from_secs(10))
        };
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
        self.cues.clear();
        if let Some(renderer) = &mut self.styled {
            renderer.clear();
        }
        self.eof = false;
        Ok(())
    }

    pub(crate) fn needs_data(&self, position: Duration) -> bool {
        !self.eof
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
            self.read_packet(Some(position))?;
        }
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
            return Ok(Some(text.into()));
        }
        Ok(Some(first.text.clone()))
    }

    fn read_packet(&mut self, position: Option<Duration>) -> Result<(), String> {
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
                    let result = if let Some(position) = position {
                        bitmap.push(&sub, &*d.codec, at, position)
                    } else {
                        let start =
                            at.saturating_add(Duration::from_millis(sub.start_display_time.into()));
                        if let Some(last) = self.cues.last_mut() {
                            last.end = start;
                        }
                        if sub.num_rects > 0 {
                            self.cues.push(Cue {
                                start,
                                end: Duration::MAX,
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
                                renderer.push(
                                    event,
                                    start.saturating_add(offset),
                                    end.saturating_sub(offset),
                                );
                                continue;
                            }
                            plain_ass(&event.to_string_lossy())
                        } else if !rect.text.is_null() {
                            CStr::from_ptr(rect.text).to_string_lossy().into_owned()
                        } else {
                            continue;
                        };
                        if !text.trim().is_empty() {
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

fn ass_renderer(stream: &Decoder) -> Result<Option<crate::ass::Renderer>, String> {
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
        let input = &*stream.input;
        let mut budget = 32 * 1024 * 1024;
        let fonts = (0..input.nb_streams).filter_map(|i| {
            let par = &*(*(*input.streams.add(i as usize))).codecpar;
            if !matches!(par.codec_id, AV_CODEC_ID_TTF | AV_CODEC_ID_OTF)
                || par.extradata.is_null()
                || par.extradata_size <= 0
                || par.extradata_size > budget
            {
                return None;
            }
            budget -= par.extradata_size;
            Some(std::slice::from_raw_parts(
                par.extradata,
                par.extradata_size as usize,
            ))
        });
        crate::ass::Renderer::new(header, fonts.take(128)).map(Some)
    }
}

// FFmpeg emits ASS event fields even for SubRip and mov_text. Keep commas
// in the last field and render dialogue as plain text.
fn plain_ass(event: &str) -> String {
    let text = event.splitn(9, ',').nth(8).unwrap_or(event);
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' if chars.peek() == Some(&'\\') => {
                for ch in chars.by_ref() {
                    if ch == '}' {
                        break;
                    }
                }
            }
            '\\' if matches!(chars.peek(), Some('N' | 'n' | 'h')) => {
                out.push(if chars.next() == Some('h') { ' ' } else { '\n' });
            }
            _ => out.push(c),
        }
    }
    out
}

#[test]
fn ass_plain_text_preserves_commas_and_breaks() {
    assert_eq!(
        plain_ass(r"0,0,Default,,0,0,0,,{\i1}Hello, world!\N你好"),
        "Hello, world!\n你好"
    );
}
