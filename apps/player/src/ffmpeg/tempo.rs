//! Pitch-preserving speed conversion of packed stereo PCM on the playback thread.
use super::{PLAYER_AGAIN, check, sys::*};
use std::{
    ffi::{CStr, CString},
    ptr::{null, null_mut},
};

type Stereo = [f32; 2];

pub(crate) struct Tempo {
    graph: *mut AVFilterGraph,
    source: *mut AVFilterContext,
    sink: *mut AVFilterContext,
    frame: *mut AVFrame,
    rate: i32,
    pts: i64,
    speed: f64,
    leading_silence: u64,
}

impl Drop for Tempo {
    fn drop(&mut self) {
        // SAFETY: The graph owns all filters, including partial builds.
        unsafe {
            av_frame_free(&mut self.frame);
            avfilter_graph_free(&mut self.graph);
        }
    }
}

impl Tempo {
    pub(crate) fn new(rate: u32, speed: f64) -> Result<Self, String> {
        let rate = i32::try_from(rate).map_err(|_| "Invalid audio rate")?;
        // SAFETY: All graph resources stay on this thread until Drop.
        unsafe {
            let mut this = Self {
                graph: avfilter_graph_alloc(),
                source: null_mut(),
                sink: null_mut(),
                frame: av_frame_alloc(),
                rate,
                pts: 0,
                speed,
                leading_silence: 0,
            };
            if this.graph.is_null() || this.frame.is_null() {
                return Err("Cannot allocate tempo filter".into());
            }
            let source = CString::new(format!(
                "time_base=1/{rate}:sample_rate={rate}:sample_fmt=flt:channel_layout=stereo"
            ))
            .unwrap();
            this.source = this.filter(c"abuffer", Some(&source))?;
            // Keep each stage in the overlap-add range. Below 0.5 atempo
            // rejects the rate, and above 2 it skips samples.
            let mut previous = this.source;
            let first = speed.clamp(0.5, 2.);
            for factor in [first, speed / first] {
                if factor == 1. {
                    continue;
                }
                let args = CString::new(format!("tempo={factor}")).unwrap();
                let tempo = this.filter(c"atempo", Some(&args))?;
                check(avfilter_link(previous, 0, tempo, 0))?;
                previous = tempo;
            }
            this.sink = this.filter(c"abuffersink", None)?;
            check(avfilter_link(previous, 0, this.sink, 0))?;
            check(avfilter_graph_config(this.graph, null_mut()))?;
            Ok(this)
        }
    }

    fn filter(&self, name: &CStr, args: Option<&CStr>) -> Result<*mut AVFilterContext, String> {
        // SAFETY: FFmpeg copies the argument string during initialization.
        unsafe {
            let filter = avfilter_get_by_name(name.as_ptr());
            if filter.is_null() {
                return Err(format!(
                    "FFmpeg filter {} is unavailable",
                    name.to_string_lossy()
                ));
            }
            let mut ctx = null_mut();
            check(avfilter_graph_create_filter(
                &mut ctx,
                filter,
                name.as_ptr(),
                args.map_or(null(), CStr::as_ptr),
                null_mut(),
                self.graph,
            ))?;
            Ok(ctx)
        }
    }

    /// Passing None flushes the tail when the decoder reaches EOF.
    pub(crate) fn process(
        &mut self,
        input: Option<&[Stereo]>,
        output: &mut Vec<Stereo>,
    ) -> Result<(), String> {
        // atempo aligns overlapping waveforms. All-zero windows have no
        // correlation peak and can shift the first audible sample by tens
        // of milliseconds. Scale that prefix exactly, rounding cumulatively.
        let input = if self.pts == 0
            && let Some(samples) = input
        {
            let silent = samples.iter().take_while(|s| **s == [0.; 2]).count();
            let scaled = |frames: u64| (frames as f64 / self.speed).round() as usize;
            let previous = scaled(self.leading_silence);
            self.leading_silence += silent as u64;
            output.resize(
                output.len() + (scaled(self.leading_silence) - previous),
                [0.; 2],
            );
            if silent == samples.len() {
                return Ok(());
            }
            Some(&samples[silent..])
        } else {
            input
        };
        // SAFETY: av_frame_get_buffer allocates the specified packed stereo layout.
        // The source consumes that frame, and sink output is copied before unref.
        unsafe {
            let frame = if let Some(samples) = input {
                let f = &mut *self.frame;
                f.format = AV_SAMPLE_FMT_FLT;
                f.sample_rate = self.rate;
                f.nb_samples = i32::try_from(samples.len()).map_err(|_| "PCM block too large")?;
                av_channel_layout_default(&mut f.ch_layout, 2);
                f.pts = self.pts;
                self.pts += i64::from(f.nb_samples);
                check(av_frame_get_buffer(self.frame, 0))?;
                std::ptr::copy_nonoverlapping(
                    samples.as_ptr(),
                    (*self.frame).data[0].cast(),
                    samples.len(),
                );
                self.frame
            } else {
                null_mut()
            };
            check(av_buffersrc_add_frame_flags(self.source, frame, 0))?;
            loop {
                match av_buffersink_get_frame(self.sink, self.frame) {
                    PLAYER_EOF | PLAYER_AGAIN => break,
                    rc => {
                        check(rc)?;
                    }
                }
                let f = &*self.frame;
                if f.format != AV_SAMPLE_FMT_FLT
                    || f.ch_layout.nb_channels != 2
                    || f.nb_samples <= 0
                    || f.data[0].is_null()
                {
                    return Err("Unexpected tempo output format".into());
                }
                output.extend_from_slice(std::slice::from_raw_parts(
                    f.data[0].cast(),
                    f.nb_samples as usize,
                ));
                av_frame_unref(self.frame);
            }
        }
        Ok(())
    }
}

#[test]
fn tempo_changes_duration_without_transposing_a_tone() {
    for speed in [0.25, 0.37, 0.5, 0.75, 1.1, 1.25, 1.5, 2.0, 2.73, 4.] {
        let mut tempo = Tempo::new(48000, speed).unwrap();
        let pcm: Vec<_> = (0..96000)
            .map(|i| [(i as f32 * std::f32::consts::TAU * 440. / 48000.).sin() * 0.5; 2])
            .collect();
        let mut result = Vec::new();
        for samples in pcm.chunks(1024) {
            tempo.process(Some(samples), &mut result).unwrap();
        }
        tempo.process(None, &mut result).unwrap();
        // Each half-speed stage may leave a partial overlap at EOF.
        assert!(
            result.len().abs_diff((96000. / speed) as usize)
                < if speed < 0.5 { 4096 } else { 2048 },
            "{speed}: {} samples",
            result.len()
        );
        let cycles = result
            .windows(2)
            .filter(|pair| pair[0][0] < 0. && pair[1][0] >= 0.)
            .count();
        let hz = cycles as f64 * 48000. / result.len() as f64;
        assert!((hz - 440.).abs() < 4., "{speed}: {hz}");
    }
}

#[test]
fn leading_silence_has_sample_accurate_duration_across_chunks() {
    for speed in [0.25, 0.37, 0.5, 0.75, 1.1, 1.25, 1.5, 2.0, 2.73, 4.] {
        let mut tempo = Tempo::new(48_000, speed).unwrap();
        let mut result = Vec::new();
        for samples in vec![[0.; 2]; 17_369].chunks(131) {
            tempo.process(Some(samples), &mut result).unwrap();
        }
        tempo.process(None, &mut result).unwrap();
        assert_eq!(result.len(), (17_369.0 / speed).round() as usize);
        assert!(result.iter().all(|frame| *frame == [0.; 2]));
    }
}

#[test]
fn extreme_rates_have_bounded_drift_across_a_minute() {
    let rate = 48_000;
    for speed in [0.25, 0.37, 1.37, 2.73, 4.] {
        let mut tempo = Tempo::new(rate, speed).unwrap();
        let mut output = Vec::new();
        let mut count = 0;
        for chunk in 0..3000 {
            let mut frames = [[0.; 2]; 960];
            for (i, frame) in frames.iter_mut().enumerate() {
                let t = (chunk * 960 + i) as f64 / f64::from(rate);
                *frame = [(t * 440. * std::f64::consts::TAU).sin() as f32; 2];
            }
            tempo.process(Some(&frames), &mut output).unwrap();
            count += output.len();
            output.clear();
        }
        tempo.process(None, &mut output).unwrap();
        let elapsed = (count + output.len()) as f64 / f64::from(rate);
        let drift = elapsed * speed - 60.;
        eprintln!("{speed}× media clock drift {drift:.4}s");
        assert!(drift.abs() < 0.065, "{speed}× drift {drift}");
    }
}
