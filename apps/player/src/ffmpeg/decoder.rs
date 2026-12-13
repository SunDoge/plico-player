use std::{
    ffi::{CStr, c_void},
    ptr::{null, null_mut},
    time::Duration,
};

use super::{PLAYER_AGAIN, check, sys::*};

mod demux;
#[cfg(test)]
pub(crate) mod test_http;
pub(crate) use demux::SharedInput;
mod source;
pub(crate) use source::{Source, StreamIo, download_subtitle};
mod captions;
mod sidecars;
mod temporal;
pub(crate) use sidecars::suffix as subtitle_suffix;
pub(crate) use temporal::RenderFrames;
mod replay;
mod tracks;
use crate::native::VideoFrame;
pub(crate) use captions::{AssScript, Captions, Cue, Indexed};
pub(crate) use replay::ReplayLevels;
#[cfg(test)]
pub(crate) use tracks::Chapter;
pub(crate) use tracks::{Track, Tracks};

unsafe extern "C" {
    fn video_orientation(frame: *const AVFrame, stream: *const AVStream) -> i32;
}

const MICROS: AVRational = AVRational {
    num: 1,
    den: 1_000_000,
};

// The format context is owned either directly or by shared's original
// Input. The codec, frames and scratch packet are always decoder-local.
// Null pointers during construction let Drop handle partial initialization.
pub(crate) struct Decoder {
    input: *mut AVFormatContext,
    shared: Option<SharedInput>,
    follower: bool,
    network: Option<std::sync::Arc<source::Network>>,
    codec: *mut AVCodecContext,
    packet: *mut AVPacket,
    frame: *mut AVFrame,
    spare: *mut AVFrame,
    ahead: Option<VideoFrame>,
    history: temporal::History,
    index: i32,
    base: AVRational,
    origin: i64,
    draining: bool,
    pub(super) pts: i64,
    next_pts: i64,
}

impl Drop for Decoder {
    fn drop(&mut self) {
        // SAFETY: Each free function accepts a null handle and clears its slot.
        unsafe {
            self.history.clear();
            av_frame_free(&mut self.frame);
            av_frame_free(&mut self.spare);
            av_packet_free(&mut self.packet);
            avcodec_free_context(&mut self.codec);
            if let Some(shared) = &self.shared {
                shared.remove(self.index);
            } else {
                avformat_close_input(&mut self.input);
            }
        }
    }
}

// Keep an input without a codec out of frame/seek APIs.
pub(crate) struct Input(Decoder);

impl Input {
    #[cfg(test)]
    pub(crate) fn open(path: &CStr) -> Result<Self, String> {
        Self::from_source(Source::local(path))
    }

    pub(crate) fn from_source(source: Source<'_>) -> Result<Self, String> {
        Decoder::from_source(source).map(Self)
    }

    pub(crate) fn video_track(self, index: i32) -> Result<Decoder, String> {
        self.0
            .decode(AVMEDIA_TYPE_VIDEO, index, |_| Ok(()))?
            .ok_or_else(|| "No video track".into())
    }

    pub(crate) fn tracks(&self) -> Tracks {
        self.0.tracks()
    }

    pub(crate) fn info(&self) -> (Option<Duration>, bool) {
        (self.0.duration(), self.0.seekable())
    }

    pub(crate) fn audio_track(self, index: i32) -> Result<Decoder, String> {
        self.0
            .decode(AVMEDIA_TYPE_AUDIO, index, |_| Ok(()))?
            .ok_or("Audio track not found".into())
    }
}

impl Decoder {
    pub(crate) fn follows_video(&self) -> bool {
        self.follower
    }

    pub(crate) fn network_preview(source: Source<'_>, index: i32) -> Result<Self, String> {
        let input = Self::auxiliary_input(source)?;
        if !input.seekable() {
            return Err("Thumbnail source does not support byte ranges".into());
        }
        input
            .decode(AVMEDIA_TYPE_VIDEO, index, |_| Ok(()))?
            .ok_or_else(|| "No video track".into())
    }

    pub(crate) fn video(path: &CStr, index: i32) -> Result<Self, String> {
        Input(Self::input(path)?).video_track(index)
    }

    #[cfg(any(target_os = "macos", test))]
    pub(crate) fn videotoolbox(path: &CStr, index: i32) -> Result<Self, String> {
        // Keep dav1d for AV1. FFmpeg's native AV1 decoder has no software
        // fallback when the machine cannot negotiate hardware decoding.
        Self::input(path)?
            .decode(AVMEDIA_TYPE_VIDEO, index, |codec| unsafe {
                // SAFETY: decode owns the freshly allocated codec. The default
                // get_format chooses a matching device if available and retries
                // with software formats if hardware setup fails.
                if matches!((*codec).codec_id, AV_CODEC_ID_H264 | AV_CODEC_ID_HEVC) {
                    let device = av_hwdevice_ctx_alloc(AV_HWDEVICE_TYPE_VIDEOTOOLBOX);
                    if device.is_null() {
                        return Err("VideoToolbox unavailable".into());
                    }
                    (*codec).hw_device_ctx = device;
                    check(av_hwdevice_ctx_init(device))?;
                    (*codec).thread_count = 1;
                }
                Ok(())
            })?
            .ok_or_else(|| "No video track".into())
    }

    #[cfg(any(target_os = "macos", test))]
    pub(crate) fn is_videotoolbox(&self) -> bool {
        self.frame().format == AV_PIX_FMT_VIDEOTOOLBOX
    }

    #[cfg(test)]
    pub(crate) fn audio(path: &CStr) -> Result<Option<Self>, String> {
        Self::input(path)?.decode(AVMEDIA_TYPE_AUDIO, -1, |_| Ok(()))
    }

    pub(super) fn input(path: &CStr) -> Result<Self, String> {
        Self::from_source(Source::local(path))
    }

    fn from_source(source: Source<'_>) -> Result<Self, String> {
        let mut stream = Self::empty();
        stream.open_source(source)?;
        Ok(stream)
    }

    fn empty() -> Self {
        Self {
            shared: None,
            follower: false,
            input: null_mut(),
            network: None,
            codec: null_mut(),
            packet: null_mut(),
            frame: null_mut(),
            spare: null_mut(),
            ahead: None,
            history: Default::default(),
            index: -1,
            base: MICROS,
            origin: 0,
            draining: false,
            pts: 0,
            next_pts: 0,
        }
    }

    fn decode(
        self,
        kind: AVMediaType,
        requested: i32,
        configure: impl FnOnce(*mut AVCodecContext) -> Result<(), String>,
    ) -> Result<Option<Self>, String> {
        self.decode_with(kind, requested, false, configure)
    }

    pub(super) fn decode_with(
        mut self,
        kind: AVMediaType,
        requested: i32,
        hardware: bool,
        configure: impl FnOnce(*mut AVCodecContext) -> Result<(), String>,
    ) -> Result<Option<Self>, String> {
        // SAFETY: FFmpeg validates the requested stream before returning its index.
        unsafe {
            let mut codec = null();
            let index = av_find_best_stream(self.input, kind, requested, -1, &mut codec, 0);
            if index == PLAYER_NO_STREAM {
                return Ok(None);
            }
            let index = check(index)?;
            if let Some(shared) = &self.shared {
                shared.subscribe(index)?;
                self.follower = kind == AVMEDIA_TYPE_AUDIO;
            }
            self.index = index;
            let track = *(*self.input).streams.add(index as usize);
            // FFmpeg's native AV1 decoder negotiates hardware frames. dav1d
            // is needed for CPU playback and the independent preview decoder.
            if (*(*track).codecpar).codec_id == AV_CODEC_ID_AV1 {
                let name = if hardware { c"av1" } else { c"libdav1d" };
                codec = avcodec_find_decoder_by_name(name.as_ptr());
                if codec.is_null() {
                    return Err(format!(
                        "FFmpeg is missing decoder {}",
                        name.to_string_lossy()
                    ));
                }
            }
            self.base = (*track).time_base;
            let start = (*self.input).start_time;
            if start != i64::MIN {
                self.origin = start;
            }
            self.codec = avcodec_alloc_context3(codec);
            self.packet = av_packet_alloc();
            self.frame = av_frame_alloc();
            if self.codec.is_null() || self.packet.is_null() || self.frame.is_null() {
                return Err("Could not allocate decoder".into());
            }
            check(avcodec_parameters_to_context(self.codec, (*track).codecpar))?;
            // Gapless audio decoders adjust PTS when trimming encoder delay and padding.
            (*self.codec).pkt_timebase = self.base;
            if kind == AVMEDIA_TYPE_VIDEO {
                (*self.codec).thread_count = 4;
            }
            configure(self.codec)?;
            check(avcodec_open2(self.codec, codec, null_mut()))?;
        }
        Ok(Some(self))
    }

    pub(crate) fn duration(&self) -> Option<Duration> {
        // SAFETY: A constructed Decoder owns its open input until Drop.
        u64::try_from(unsafe { (*self.input).duration })
            .ok()
            .map(Duration::from_micros)
    }

    pub(crate) fn seekable(&self) -> bool {
        // SAFETY: The optional IO context is borrowed from the open input.
        unsafe {
            let input = &*self.input;
            // HLS seeks by segment timestamp. The manifest's byte-range
            // support says nothing about the media timeline. Live playlists
            // have no finite duration and must not expose a VOD scrubber.
            if let Some(format) = input.iformat.as_ref()
                && !format.name.is_null()
                && CStr::from_ptr(format.name) == c"hls"
            {
                return input.duration > 0;
            }
            input
                .pb
                .as_ref()
                .is_some_and(|io| io.seekable & AVIO_SEEKABLE_NORMAL as i32 != 0)
        }
    }

    pub(crate) fn seek(&mut self, time: Duration) -> Result<(), String> {
        let us = i64::try_from(time.as_micros()).map_err(|_| "Position out of range")?;
        // SAFETY: This thread has exclusive access to the demuxer and decoder.
        unsafe {
            // Shared audio follows the preceding video seek. Seeking again
            // would discard the keyframe required by the video decoder.
            if !self.follower {
                let target = av_rescale_q(us.saturating_add(self.origin), MICROS, self.base);
                if let Some(shared) = &self.shared {
                    shared.seek(self.index, target)?;
                } else {
                    check(self.seek_stream(self.index, target, AVSEEK_FLAG_BACKWARD as i32))?;
                }
            }
            avcodec_flush_buffers(self.codec);
        }
        self.history.clear();
        self.ahead = None;
        if !self.spare.is_null() {
            // SAFETY: the spare is no longer queued after a seek.
            unsafe { av_frame_unref(self.spare) };
        }
        self.draining = false;
        self.next_pts = us;
        Ok(())
    }

    pub(super) fn receive(&mut self) -> Result<bool, String> {
        // SAFETY: FFmpeg releases the previous frame on receive. The packet
        // is unreferenced after every read, including rejected submissions.
        unsafe {
            loop {
                match avcodec_receive_frame(self.codec, self.frame) {
                    0 => break,
                    PLAYER_EOF => return Ok(false),
                    PLAYER_AGAIN if !self.draining => {}
                    code => {
                        check(code)?;
                        break;
                    }
                }
                loop {
                    let read = match &self.shared {
                        Some(shared) => shared.read(self.index, self.packet)?,
                        None => self.read_packet(self.packet),
                    };
                    if read == PLAYER_EOF {
                        self.draining = true;
                        check(avcodec_send_packet(self.codec, null()))?;
                        break;
                    }
                    check(read)?;
                    if (*self.packet).stream_index == self.index {
                        let sent = avcodec_send_packet(self.codec, self.packet);
                        av_packet_unref(self.packet);
                        check(sent)?;
                        break;
                    }
                    av_packet_unref(self.packet);
                }
            }
            let frame = &*self.frame;
            let mut step = av_rescale_q(frame.duration, self.base, MICROS);
            if step <= 0 && frame.sample_rate > 0 {
                step = av_rescale(frame.nb_samples.into(), 1_000_000, frame.sample_rate.into());
            }
            self.pts = match frame.best_effort_timestamp {
                i64::MIN => self.next_pts,
                pts => av_rescale_q(pts, self.base, MICROS).saturating_sub(self.origin),
            };
            self.next_pts = self
                .pts
                .saturating_add(if step > 0 { step } else { 33_333 });
        }
        Ok(true)
    }

    pub(super) fn frame(&self) -> &AVFrame {
        // SAFETY: This allocation cannot be reused while the borrow is live.
        unsafe { &*self.frame }
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn sdr_dimensions(&self) -> Option<[u32; 2]> {
        let frame = self.frame();
        if matches!(
            frame.color_trc,
            AVCOL_TRC_SMPTE2084 | AVCOL_TRC_ARIB_STD_B67
        ) || frame.color_primaries == AVCOL_PRI_BT2020
        {
            return None;
        }
        Some([frame.width.try_into().ok()?, frame.height.try_into().ok()?])
    }

    pub(crate) fn raw_frame(&self) -> *const c_void {
        self.frame.cast()
    }

    // Seek to the preceding keyframe and compare decoded timestamps, including
    // variable-rate media. Retain the lookahead for a subsequent forward step.
    pub(crate) fn previous(&mut self, before: Duration) -> Result<Option<VideoFrame>, String> {
        if before.is_zero() {
            return Ok(None);
        }
        self.allocate_spare()?;
        let tick = Duration::from_secs_f64(
            (self.base.num as f64 / self.base.den as f64).clamp(0.000001, 1.),
        );
        self.seek(before.saturating_sub(tick))?;
        let mut previous = None;
        loop {
            let next = self.next()?;
            if next.is_none_or(|f| f.position() >= before) {
                if previous.is_some() {
                    std::mem::swap(&mut self.frame, &mut self.spare);
                    self.ahead = next;
                } else {
                    return Ok(next);
                }
                return Ok(previous);
            }
            previous = next;
            std::mem::swap(&mut self.frame, &mut self.spare);
        }
    }

    pub(crate) fn next(&mut self) -> Result<Option<VideoFrame>, String> {
        self.history.advance(&mut self.frame);
        if let Some(ahead) = self.ahead.take() {
            self.pts = ahead.pts;
            std::mem::swap(&mut self.frame, &mut self.spare);
            return Ok(Some(ahead));
        }
        self.decode_next()
    }

    fn decode_next(&mut self) -> Result<Option<VideoFrame>, String> {
        if !self.receive()? {
            return Ok(None);
        }
        // SAFETY: The stream and decoded frame both belong to this input.
        let (ratio, orientation) = unsafe {
            let track = *(*self.input).streams.add(self.index as usize);
            (
                av_guess_sample_aspect_ratio(self.input, track, self.frame),
                video_orientation(self.frame, track) as u8,
            )
        };
        let aspect = if ratio.num > 0 && ratio.den > 0 {
            f64::from(ratio.num) / f64::from(ratio.den)
        } else {
            1.
        };
        Ok(Some(VideoFrame {
            interlaced: crate::placebo::interlaced(self),
            phase: Default::default(),
            pts: self.pts,
            end: self.next_pts,
            orientation,
            width: (self.frame().width as usize)
                .saturating_sub(self.frame().crop_left)
                .saturating_sub(self.frame().crop_right) as u32,
            height: (self.frame().height as usize)
                .saturating_sub(self.frame().crop_top)
                .saturating_sub(self.frame().crop_bottom) as u32,
            aspect,
        }))
    }
}
