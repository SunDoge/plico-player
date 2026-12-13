use std::ptr::{null, null_mut};

use super::{Decoder, check, sys::*};

pub(crate) struct Resampler {
    ctx: *mut SwrContext,
    layout: AVChannelLayout,
    rate: i32,
    format: i32,
    pub(crate) samples: Vec<[f32; 2]>,
    pub(crate) start: i64,
    eof: bool,
}

impl Default for Resampler {
    fn default() -> Self {
        Self {
            ctx: null_mut(),
            layout: AVChannelLayout::default(),
            rate: 0,
            format: 0,
            samples: Vec::new(),
            start: 0,
            eof: false,
        }
    }
}

impl Drop for Resampler {
    fn drop(&mut self) {
        // SAFETY: Both allocations are owned here, including on setup failure.
        unsafe {
            swr_free(&mut self.ctx);
            av_channel_layout_uninit(&mut self.layout);
        }
    }
}

impl Resampler {
    pub(crate) fn fill(&mut self, decoder: &mut Decoder, rate: i32) -> Result<bool, String> {
        loop {
            if !self.eof {
                self.eof = !decoder.receive()?;
            }
            // SAFETY: The decoded planes are borrowed until swr_convert returns.
            // Output is a writable array of packed stereo f32 frames.
            unsafe {
                let (input, count) = if self.eof {
                    if self.ctx.is_null() {
                        return Ok(false);
                    }
                    self.start = self.start.saturating_add(self.samples.len() as i64);
                    (null(), 0)
                } else {
                    let frame = decoder.frame();
                    if self.ctx.is_null()
                        || self.rate != frame.sample_rate
                        || self.format != frame.format
                        || av_channel_layout_compare(&self.layout, &frame.ch_layout) != 0
                    {
                        self.configure(frame, rate)?;
                    }
                    self.start = av_rescale(decoder.pts, rate.into(), 1_000_000)
                        .saturating_sub(swr_get_delay(self.ctx, rate.into()));
                    (
                        frame.extended_data.cast::<*const u8>().cast_const(),
                        frame.nb_samples,
                    )
                };
                let capacity = check(swr_get_out_samples(self.ctx, count))?.max(1);
                self.samples.resize(capacity as usize, [0.; 2]);
                let output = self.samples.as_mut_ptr().cast::<u8>();
                let written = check(swr_convert(self.ctx, &output, capacity, input, count))?;
                self.samples.truncate(written as usize);
                if written > 0 || self.eof {
                    return Ok(written > 0);
                }
            }
        }
    }

    fn configure(&mut self, frame: &AVFrame, rate: i32) -> Result<(), String> {
        let mut stereo = AVChannelLayout::default();
        // SAFETY: The stereo layout has a native mask. swr copies both layouts.
        unsafe {
            av_channel_layout_default(&mut stereo, 2);
            swr_free(&mut self.ctx);
            check(swr_alloc_set_opts2(
                &mut self.ctx,
                &stereo,
                AV_SAMPLE_FMT_FLT,
                rate,
                &frame.ch_layout,
                frame.format,
                frame.sample_rate,
                0,
                null_mut(),
            ))?;
            check(swr_init(self.ctx))?;
            av_channel_layout_uninit(&mut self.layout);
            check(av_channel_layout_copy(&mut self.layout, &frame.ch_layout))?;
        }
        self.rate = frame.sample_rate;
        self.format = frame.format;
        Ok(())
    }
}
