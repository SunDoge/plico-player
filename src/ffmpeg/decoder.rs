use std::{
    ffi::{CStr, c_void},
    ptr::{null, null_mut},
    time::Duration,
};

use super::{check, sys::*};
use crate::native::VideoFrame;

const MICROS: AVRational = AVRational {
    num: 1,
    den: 1_000_000,
};

// All four allocations belong to the same playback thread. Null pointers are
// valid during construction so Drop also handles partial initialization.
pub(crate) struct Decoder {
    input: *mut AVFormatContext,
    codec: *mut AVCodecContext,
    packet: *mut AVPacket,
    frame: *mut AVFrame,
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
            av_frame_free(&mut self.frame);
            av_packet_free(&mut self.packet);
            avcodec_free_context(&mut self.codec);
            avformat_close_input(&mut self.input);
        }
    }
}

impl Decoder {
    pub(crate) fn video(path: &CStr) -> Result<Self, String> {
        Self::open(path, AVMEDIA_TYPE_VIDEO, |_| Ok(()))?.ok_or_else(|| "No video track".into())
    }

    pub(crate) fn audio(path: &CStr) -> Result<Option<Self>, String> {
        Self::open(path, AVMEDIA_TYPE_AUDIO, |_| Ok(()))
    }

    pub(super) fn open(
        path: &CStr,
        kind: AVMediaType,
        configure: impl FnOnce(*mut AVCodecContext) -> Result<(), String>,
    ) -> Result<Option<Self>, String> {
        let mut stream = Self {
            input: null_mut(),
            codec: null_mut(),
            packet: null_mut(),
            frame: null_mut(),
            index: -1,
            base: MICROS,
            origin: 0,
            draining: false,
            pts: 0,
            next_pts: 0,
        };
        // SAFETY: The path remains live until open returns. Only access the
        // selected track after FFmpeg has returned a valid stream index.
        unsafe {
            check(avformat_open_input(
                &mut stream.input,
                path.as_ptr(),
                null(),
                null_mut(),
            ))?;
            check(avformat_find_stream_info(stream.input, null_mut()))?;
            let mut codec = null();
            let index = av_find_best_stream(stream.input, kind, -1, -1, &mut codec, 0);
            if index == PLAYER_NO_STREAM {
                return Ok(None);
            }
            stream.index = check(index)?;
            let track = *(*stream.input).streams.add(index as usize);
            stream.base = (*track).time_base;
            let start = (*stream.input).start_time;
            if start != i64::MIN {
                stream.origin = start;
            }
            stream.codec = avcodec_alloc_context3(codec);
            stream.packet = av_packet_alloc();
            stream.frame = av_frame_alloc();
            if stream.codec.is_null() || stream.packet.is_null() || stream.frame.is_null() {
                return Err("Could not allocate decoder".into());
            }
            check(avcodec_parameters_to_context(
                stream.codec,
                (*track).codecpar,
            ))?;
            if kind == AVMEDIA_TYPE_VIDEO {
                (*stream.codec).thread_count = 4;
            }
            configure(stream.codec)?;
            check(avcodec_open2(stream.codec, codec, null_mut()))?;
        }
        Ok(Some(stream))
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
            (*self.input)
                .pb
                .as_ref()
                .is_some_and(|io| io.seekable & AVIO_SEEKABLE_NORMAL as i32 != 0)
        }
    }

    pub(crate) fn seek(&mut self, time: Duration) -> Result<(), String> {
        let us = i64::try_from(time.as_micros()).map_err(|_| "Position out of range")?;
        // SAFETY: This thread has exclusive access to the demuxer and decoder.
        unsafe {
            let target = av_rescale_q(us.saturating_add(self.origin), MICROS, self.base);
            check(av_seek_frame(
                self.input,
                self.index,
                target,
                AVSEEK_FLAG_BACKWARD as i32,
            ))?;
            avcodec_flush_buffers(self.codec);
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
                    let read = av_read_frame(self.input, self.packet);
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

    pub(crate) fn raw_frame(&self) -> *const c_void {
        self.frame.cast()
    }

    pub(crate) fn next(&mut self) -> Result<Option<VideoFrame>, String> {
        if !self.receive()? {
            return Ok(None);
        }
        // SAFETY: The stream and decoded frame both belong to this input.
        let ratio = unsafe {
            let track = *(*self.input).streams.add(self.index as usize);
            av_guess_sample_aspect_ratio(self.input, track, self.frame)
        };
        let aspect = if ratio.num > 0 && ratio.den > 0 {
            f64::from(ratio.num) / f64::from(ratio.den)
        } else {
            1.
        };
        Ok(Some(VideoFrame {
            pts: self.pts,
            end: self.next_pts,
            width: self.frame().width as u32,
            height: self.frame().height as u32,
            aspect,
        }))
    }
}
