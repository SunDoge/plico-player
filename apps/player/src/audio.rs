use crate::{
    ffmpeg::{Decoder, Resampler, Tempo},
    playback::Speed,
};
use cpal::{
    FromSample, SampleFormat, SizedSample,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};

mod equalizer;
mod limiter;
mod mix;
pub(crate) use mix::{Channels, Mix, ReplayGain};
mod output;
pub(crate) use equalizer::{Equalizer, FREQUENCIES};
pub(crate) use output::{Devices, OutputId, output_devices};

type Stereo = [f32; 2];

struct Queue {
    samples: VecDeque<Stereo>,
    playing: bool,
    gain: f32,
    mixer: mix::Mixer,
    limiter: limiter::Limiter,
    rate: u32,
    // Device frames consumed since the latest seek, speed or offset change.
    cursor: i64,
    // Each entry starts a block of actual media, excluding callback silence.
    // A device can request several blocks ahead of the audible position.
    anchors: VecDeque<(i64, Instant)>,
}

impl Queue {
    fn new(rate: u32) -> Self {
        Self {
            samples: VecDeque::with_capacity(rate as usize / 6),
            playing: false,
            gain: 1.0,
            mixer: Default::default(),
            limiter: limiter::Limiter::new(rate),
            rate,
            cursor: 0,
            anchors: VecDeque::with_capacity(64),
        }
    }

    fn position(&self, now: Instant) -> i64 {
        let mut end = self.cursor;
        for &(start, at) in self.anchors.iter().rev() {
            if now >= at {
                let frames = ((now - at).as_secs_f64() * f64::from(self.rate)) as i64;
                return start.saturating_add(frames).min(end);
            }
            // Never extrapolate a later block backwards across an underrun
            // or a pause. The previous block ends at this media cursor.
            end = start;
        }
        end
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
        // Bound history without growing the deque on the audio thread.
        if self.anchors.len() == self.anchors.capacity() {
            self.anchors.pop_front();
        }
        let at = self.anchors.back().map_or(at, |&(_, prev)| at.max(prev));
        self.anchors.push_back((self.cursor, at));
        for frame in data.chunks_exact_mut(channels) {
            let Some(input) = self.samples.pop_front() else {
                break;
            };
            self.cursor += 1;
            let [left, right] = self.mixer.apply(input);
            if self.gain == 0. {
                continue;
            }
            let mut samples = [left * self.gain, right * self.gain];
            if channels == 1 {
                samples = [(samples[0] + samples[1]) * 0.5; 2];
            }
            if self.mixer.limiting() {
                samples = self.limiter.apply(samples);
            }
            frame[0] = T::from_sample(samples[0].clamp(-1., 1.));
            if channels > 1 {
                frame[1] = T::from_sample(samples[1].clamp(-1., 1.));
            }
        }
    }
}

pub(crate) struct Audio {
    output: Option<cpal::Stream>,
    device: OutputId,
    last_restart: Option<Instant>,
    pending_failure: Option<(Instant, i64, cpal::Error)>,
    queue: Arc<Mutex<Queue>>,
    failed: mpsc::Receiver<cpal::Error>,
    decoder: Decoder,
    // Separate source time from the number of frames consumed by the device.
    origin: Duration,
    source_cursor: i64,
    speed: Speed,
    equalizer: equalizer::Processor,
    tempo: Option<Tempo>,
    converted: Vec<Stereo>,
    pcm: Resampler,
    offset: usize,
    eof: bool,
}

impl Audio {
    pub(crate) fn follows_video(&self) -> bool {
        self.decoder.follows_video()
    }

    #[cfg(test)]
    fn open(path: &std::ffi::CStr) -> Result<Option<Self>, String> {
        let Some(decoder) = Decoder::audio(path)? else {
            return Ok(None);
        };
        Self::from_decoder(decoder, None).map(Some)
    }

    pub(crate) fn from_decoder(decoder: Decoder, device: OutputId) -> Result<Self, String> {
        let endpoint = output::Endpoint::open(&device, None)?;
        Ok(Self::new(decoder, device, Some(endpoint)))
    }

    // A playlist can advance after headphones have been unplugged. Preserve
    // the decoder so a manual device change can resume without reopening.
    pub(crate) fn start(
        decoder: Decoder,
        device: OutputId,
    ) -> Result<(Self, Option<String>), String> {
        match output::Endpoint::open(&device, None) {
            Ok(endpoint) => Ok((Self::new(decoder, device, Some(endpoint)), None)),
            Err(e) if device.is_some() => Ok((Self::new(decoder, device, None), Some(e))),
            Err(e) => Err(e),
        }
    }

    fn new(decoder: Decoder, device: OutputId, endpoint: Option<output::Endpoint>) -> Self {
        let (output, queue, failed) = match endpoint {
            Some(endpoint) => (Some(endpoint.stream), endpoint.queue, endpoint.failed),
            None => (
                None,
                Arc::new(Mutex::new(Queue::new(48_000))),
                mpsc::channel().1,
            ),
        };
        let levels = decoder.replay_levels();
        let rate = {
            let mut q = queue.lock().unwrap();
            q.mixer.source(levels);
            q.rate
        };
        let equalizer = equalizer::Processor::new(rate);
        Self {
            device,
            output,
            last_restart: None,
            pending_failure: None,
            queue,
            failed,
            decoder,
            origin: Duration::ZERO,
            source_cursor: 0,
            speed: Speed::NORMAL,
            equalizer,
            tempo: None,
            converted: Vec::new(),
            pcm: Resampler::default(),
            offset: 0,
            eof: false,
        }
    }

    // The output clock stays on the video timeline. Only the input cursor
    // moves. A negative cursor produces leading silence via the normal PTS
    // gap handling, before time stretching.
    pub(crate) fn retime(
        &mut self,
        position: Duration,
        speed: Speed,
        delay_ms: i32,
        mut replacement: Option<Decoder>,
    ) -> Result<(), String> {
        let tempo = self.make_tempo(speed)?;
        let decoder = replacement.as_mut().unwrap_or(&mut self.decoder);
        let source_us = position.as_micros() as i128 - i128::from(delay_ms) * 1_000;
        let source = Duration::from_micros(source_us.clamp(0, u64::MAX as i128) as u64);
        // Advancing sound near the end can put its source beyond EOF. Seek
        // inside the file and let the cursor discard the remaining samples.
        let target = decoder.duration().map_or(source, |duration| {
            source.min(duration.saturating_sub(Duration::from_micros(1)))
        });
        decoder.seek(target)?;
        let levels = replacement.as_ref().map(Decoder::replay_levels);
        if let Some(decoder) = replacement {
            self.decoder = decoder;
        }
        self.origin = position;
        self.speed = speed;
        self.tempo = tempo;
        self.equalizer.reset();
        self.converted.clear();
        self.pcm = Resampler::default();
        self.offset = 0;
        self.eof = false;
        let mut q = self.queue.lock().unwrap();
        q.samples.clear();
        q.limiter.reset();
        if let Some(levels) = levels {
            q.mixer.source(levels);
        }
        q.anchors.clear();
        q.cursor = 0;
        if let Some((_, cursor, _)) = &mut self.pending_failure {
            *cursor = 0;
        }
        self.source_cursor = (source_us as f64 * f64::from(q.rate) / 1_000_000.).round() as i64;
        Ok(())
    }

    fn make_tempo(&self, speed: Speed) -> Result<Option<Tempo>, String> {
        let rate = self.queue.lock().unwrap().rate;
        (speed != Speed::NORMAL)
            .then(|| Tempo::new(rate, speed.factor()))
            .transpose()
    }

    pub(crate) fn play(&self, playing: bool) {
        self.queue.lock().unwrap().playing = playing;
    }

    pub(crate) fn set_equalizer(&mut self, settings: Equalizer) {
        self.equalizer.set(settings);
        if self.source_cursor == 0 && self.queue.lock().unwrap().samples.is_empty() {
            self.equalizer.reset();
        }
    }

    pub(crate) fn replay_levels(&self) -> crate::ffmpeg::ReplayLevels {
        self.queue.lock().unwrap().mixer.levels
    }

    pub(crate) fn set_mix(&self, mix: Mix) {
        let mut queue = self.queue.lock().unwrap();
        // Crossfade for 10 ms during playback, apply immediately before starting.
        let frames = if queue.playing { queue.rate / 100 } else { 0 };
        if !mix.limiter {
            queue.limiter.reset();
        }
        queue.mixer.set(mix, frames);
    }

    pub(crate) fn set_gain(&self, gain: f32) {
        let mut queue = self.queue.lock().unwrap();
        if gain == 0. {
            queue.limiter.reset();
        }
        queue.gain = gain;
    }

    pub(crate) fn tick(&mut self) -> Result<Option<Duration>, String> {
        // ALSA may report an I/O error on startup and continue delivering
        // callbacks. Give the stream a chance to drain PCM before reopening.
        if let Ok(error) = self.failed.try_recv()
            && self.pending_failure.is_none()
        {
            let cursor = self.queue.lock().unwrap().cursor;
            self.pending_failure = Some((Instant::now(), cursor, error));
        }
        if let Some((since, cursor, error)) = self.pending_failure.take() {
            let current = self.queue.lock().unwrap().cursor;
            if current == cursor {
                if since.elapsed() >= Duration::from_millis(150) {
                    self.recover(error)?;
                } else {
                    self.pending_failure = Some((since, cursor, error));
                }
            }
        }
        let (rate, room) = {
            let q = self.queue.lock().unwrap();
            (
                q.rate,
                (q.rate as usize / 6).saturating_sub(q.samples.len()),
            )
        };
        // Filter outside the callback lock. Preserve the source PTS gaps before
        // applying tempo, so both silence and decoded samples scale together.
        self.converted.clear();
        while !self.eof && self.converted.len() < room {
            if self.offset >= self.pcm.samples.len() {
                if !self.pcm.fill(&mut self.decoder, rate as i32)? {
                    self.eof = true;
                    if let Some(filter) = &mut self.tempo {
                        filter.process(None, &mut self.converted)?;
                    }
                    break;
                }
                self.offset = 0;
            }
            let start = self.pcm.start.saturating_add(self.offset as i64);
            let available = self.pcm.samples.len() - self.offset;
            if start < self.source_cursor {
                self.offset += available.min(self.source_cursor.abs_diff(start) as usize);
                continue;
            }
            const SILENCE: [Stereo; 1024] = [[0.; 2]; 1024];
            let limit = if self.tempo.is_some() {
                1024
            } else {
                room - self.converted.len()
            };
            let input = if start > self.source_cursor {
                let gap = limit
                    .min(SILENCE.len())
                    .min(start.abs_diff(self.source_cursor) as usize);
                &SILENCE[..gap]
            } else {
                let begin = self.offset;
                self.offset += available.min(limit);
                &self.pcm.samples[begin..self.offset]
            };
            self.source_cursor += input.len() as i64;
            if let Some(filter) = &mut self.tempo {
                filter.process(Some(input), &mut self.converted)?;
            } else {
                self.converted.extend_from_slice(input);
            }
        }
        self.equalizer.process(&mut self.converted);
        let mut q = self.queue.lock().unwrap();
        q.samples.extend(&self.converted);
        let position = q.position(Instant::now());
        if self.eof && q.samples.is_empty() && position >= q.cursor {
            return Ok(None);
        }
        Ok(Some(self.origin.saturating_add(Duration::from_secs_f64(
            position as f64 * self.speed.factor() / f64::from(rate),
        ))))
    }
}

#[cfg(test)]
mod tests;
