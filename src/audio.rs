use crate::ffmpeg::{Decoder, Resampler};
use cpal::{
    FromSample, SampleFormat, SizedSample,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use std::{
    collections::VecDeque,
    ffi::CStr,
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};

type Stereo = [f32; 2];

struct Queue {
    samples: VecDeque<Stereo>,
    playing: bool,
    muted: bool,
    rate: u32,
    // Media sample at the start of the next output callback.
    cursor: i64,
    // Media sample and predicted device time of the last submitted block.
    anchor: Option<(i64, Instant)>,
}

impl Queue {
    fn new(rate: u32) -> Self {
        Self {
            samples: VecDeque::with_capacity(rate as usize / 6),
            playing: false,
            muted: false,
            rate,
            cursor: 0,
            anchor: None,
        }
    }

    fn position(&self, now: Instant) -> i64 {
        let Some((start, at)) = self.anchor else {
            return self.cursor;
        };
        let elapsed = if now >= at {
            (now - at).as_secs_f64()
        } else {
            -(at - now).as_secs_f64()
        };
        start
            .saturating_add((elapsed * f64::from(self.rate)) as i64)
            .clamp(0, self.cursor)
    }

    fn output<T: SizedSample + FromSample<f32>>(
        &mut self,
        data: &mut [T],
        channels: usize,
        at: Instant,
    ) {
        if !self.playing || self.samples.is_empty() {
            return;
        }
        self.anchor = Some((self.cursor, at));
        for frame in data.chunks_exact_mut(channels) {
            let Some([left, right]) = self.samples.pop_front() else {
                break;
            };
            self.cursor += 1;
            if self.muted {
                continue;
            }
            if channels == 1 {
                frame[0] = T::from_sample((left + right) * 0.5);
            } else {
                frame[0] = T::from_sample(left);
                frame[1] = T::from_sample(right);
            }
        }
    }
}

fn stream<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    queue: Arc<Mutex<Queue>>,
    failed: mpsc::SyncSender<cpal::Error>,
) -> Result<cpal::Stream, String> {
    let channels = usize::from(config.channels);
    device
        .build_output_stream(
            config,
            move |data: &mut [T], info| {
                data.fill(T::EQUILIBRIUM);
                // Never wait on decoding, IO or the producer on the audio thread.
                if let Ok(mut queue) = queue.try_lock() {
                    let stamp = info.timestamp();
                    let latency = stamp.playback.duration_since(stamp.callback);
                    queue.output(data, channels, Instant::now() + latency);
                }
            },
            move |error| {
                if !matches!(
                    error.kind(),
                    cpal::ErrorKind::DeviceChanged
                        | cpal::ErrorKind::Xrun
                        | cpal::ErrorKind::RealtimeDenied
                ) {
                    let _ = failed.try_send(error);
                }
            },
            None,
        )
        .map_err(|e| e.to_string())
}

pub(crate) struct Audio {
    _stream: cpal::Stream,
    queue: Arc<Mutex<Queue>>,
    failed: mpsc::Receiver<cpal::Error>,
    decoder: Decoder,
    pcm: Resampler,
    offset: usize,
    eof: bool,
}

impl Audio {
    pub(crate) fn open(path: &CStr) -> Result<Option<Self>, String> {
        let Some(decoder) = Decoder::audio(path)? else {
            return Ok(None);
        };
        let device = cpal::default_host()
            .default_output_device()
            .ok_or("No audio output device")?;
        let config = device.default_output_config().map_err(|e| e.to_string())?;
        let queue = Arc::new(Mutex::new(Queue::new(config.sample_rate())));
        let (tx, failed) = mpsc::sync_channel(1);
        let open = match config.sample_format() {
            SampleFormat::F32 => stream::<f32>,
            SampleFormat::I16 => stream::<i16>,
            SampleFormat::I32 => stream::<i32>,
            SampleFormat::U16 => stream::<u16>,
            SampleFormat::F64 => stream::<f64>,
            SampleFormat::I24 => stream::<cpal::I24>,
            format => return Err(format!("Unsupported audio format {format}")),
        };
        let output = open(&device, config.into(), queue.clone(), tx)?;
        output.play().map_err(|e| e.to_string())?;
        Ok(Some(Self {
            _stream: output,
            queue,
            failed,
            decoder,
            pcm: Resampler::default(),
            offset: 0,
            eof: false,
        }))
    }

    pub(crate) fn play(&self, playing: bool) {
        self.queue.lock().unwrap().playing = playing;
    }

    pub(crate) fn mute(&self, muted: bool) {
        self.queue.lock().unwrap().muted = muted;
    }

    pub(crate) fn seek(&mut self, position: Duration) -> Result<(), String> {
        self.decoder.seek(position)?;
        self.pcm = Resampler::default();
        self.offset = 0;
        self.eof = false;
        let mut q = self.queue.lock().unwrap();
        q.samples.clear();
        q.anchor = None;
        q.cursor = (position.as_secs_f64() * f64::from(q.rate)).round() as i64;
        Ok(())
    }

    pub(crate) fn tick(&mut self) -> Result<Option<Duration>, String> {
        if let Ok(error) = self.failed.try_recv() {
            return Err(format!("Audio device stopped: {error:?}"));
        }
        let rate = self.queue.lock().unwrap().rate;
        let mut budget = rate as usize / 6;
        while !self.eof && budget > 0 {
            if self.offset >= self.pcm.samples.len() {
                if !self.pcm.fill(&mut self.decoder, rate as i32)? {
                    self.eof = true;
                    break;
                }
                self.offset = 0;
            }
            let mut q = self.queue.lock().unwrap();
            let room = budget.min(rate as usize / 6 - q.samples.len());
            if room == 0 {
                break;
            }
            let end = q.cursor + q.samples.len() as i64;
            let start = self.pcm.start.saturating_add(self.offset as i64);
            let available = self.pcm.samples.len() - self.offset;
            if start < end {
                self.offset += available.min(end.abs_diff(start) as usize);
                continue;
            }
            if start > end {
                let gap = room.min((start - end) as usize);
                q.samples.extend(std::iter::repeat_n([0.; 2], gap));
                budget -= gap;
            } else {
                let count = room.min(available);
                q.samples
                    .extend(&self.pcm.samples[self.offset..self.offset + count]);
                self.offset += count;
                budget -= count;
            }
        }
        let q = self.queue.lock().unwrap();
        let position = q.position(Instant::now());
        if self.eof && q.samples.is_empty() && position >= q.cursor {
            return Ok(None);
        }
        Ok(Some(Duration::from_secs_f64(
            position as f64 / f64::from(rate),
        )))
    }
}

#[cfg(test)]
mod tests;
