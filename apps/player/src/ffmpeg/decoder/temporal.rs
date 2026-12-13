//! Keep one adjacent picture on each side of the current frame for BWDIF.
//! Both field renders and paused redraws share the same references. The
//! lookahead slot doubles as the decoder's existing reverse-step buffer.
use super::*;
use crate::playback::{Deinterlace, VideoSettings};

#[repr(C)]
pub(crate) struct RenderFrames {
    current: *const c_void,
    previous: *const c_void,
    next: *const c_void,
}

#[derive(Default)]
pub(super) struct History {
    previous: *mut AVFrame,
    retain: bool,
    valid: bool,
}

impl History {
    pub(super) fn advance(&mut self, current: &mut *mut AVFrame) {
        if self.retain {
            std::mem::swap(current, &mut self.previous);
            self.valid = true;
            self.retain = false;
        } else if self.valid {
            // A skipped frame breaks adjacency. Never blend across it.
            self.clear();
        }
    }

    pub(super) fn clear(&mut self) {
        // SAFETY: this is a separate decoder-owned slot, possibly null.
        unsafe { av_frame_free(&mut self.previous) };
        self.retain = false;
        self.valid = false;
    }
}

impl Decoder {
    pub(crate) fn render_frames(
        &mut self,
        settings: VideoSettings,
    ) -> Result<RenderFrames, String> {
        let mut frames = RenderFrames {
            current: self.raw_frame(),
            previous: null(),
            next: null(),
        };
        if !settings.adaptive_fields
            || settings.deinterlace == Deinterlace::Off
            || (settings.deinterlace == Deinterlace::Auto && !crate::placebo::interlaced(self))
        {
            if self.history.retain || self.history.valid {
                self.history.clear();
            }
            return Ok(frames);
        }
        if self.history.previous.is_null() {
            // SAFETY: freed on seek, mode change or decoder destruction.
            self.history.previous = unsafe { av_frame_alloc() };
            if self.history.previous.is_null() {
                return Ok(frames);
            }
        }
        self.history.retain = true;
        if !self.history.valid {
            return Ok(frames);
        }
        self.peek_next()?;
        if self
            .ahead
            .is_some_and(|f| f.interlaced || settings.deinterlace != Deinterlace::Auto)
        {
            frames.previous = self.history.previous.cast();
            frames.next = self.spare.cast();
        }
        Ok(frames)
    }

    // Packet duration can be shorter than the interval until the next PTS.
    // Preserve the raw frame for rendering and the successor for forward steps.
    pub(crate) fn holds_at(&mut self, frame: VideoFrame, target: Duration) -> Result<bool, String> {
        if target < frame.ends_at() {
            return Ok(true);
        }
        self.peek_next()?;
        // EOF is not a gap. A short alternative track must still fail
        // selection past its end instead of freezing on its last image.
        Ok(self.ahead.is_some_and(|next| next.position() > target))
    }

    fn peek_next(&mut self) -> Result<(), String> {
        if self.ahead.is_none() {
            self.allocate_spare()?;
            let pts = self.pts;
            std::mem::swap(&mut self.frame, &mut self.spare);
            let result = self.decode_next();
            std::mem::swap(&mut self.frame, &mut self.spare);
            self.pts = pts;
            self.ahead = result?;
        }
        Ok(())
    }

    pub(super) fn allocate_spare(&mut self) -> Result<(), String> {
        if self.spare.is_null() {
            // SAFETY: decoder owns the spare until Drop.
            self.spare = unsafe { av_frame_alloc() };
            if self.spare.is_null() {
                return Err("Cannot allocate frame step buffer".into());
            }
        }
        Ok(())
    }
}
