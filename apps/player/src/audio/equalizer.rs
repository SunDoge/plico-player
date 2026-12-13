//! Stereo peaking filters on the worker's device-rate PCM, after tempo.
//! Parallel old/new banks avoid interpolating a live filter's feedback poles.
use super::Stereo;

pub(crate) const FREQUENCIES: [u32; 10] = [32, 64, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct Equalizer {
    pub enabled: bool,
    pub preamp: i8,
    pub bands: [i8; 10],
}

impl Equalizer {
    pub(crate) fn validated(mut self) -> Self {
        for gain in std::iter::once(&mut self.preamp).chain(&mut self.bands) {
            *gain = (*gain).clamp(-12, 12);
        }
        self
    }
}

struct Band {
    b0: f64,
    b1: f64,
    b2: f64,
    a2: f64,
    delay: [[f64; 2]; 2],
}

impl Band {
    fn new(rate: u32, hz: u32, db: i8) -> Self {
        // Constant-Q peaking EQ, roughly one octave wide. Normalized a1 = b1.
        let a = 10_f64.powf(f64::from(db) / 40.);
        let omega = std::f64::consts::TAU * f64::from(hz) / f64::from(rate);
        let alpha = omega.sin() / (2. * std::f64::consts::SQRT_2);
        let norm = 1. / (1. + alpha / a);
        Self {
            b0: (1. + alpha * a) * norm,
            b1: -2. * omega.cos() * norm,
            b2: (1. - alpha * a) * norm,
            a2: (1. - alpha / a) * norm,
            delay: [[0.; 2]; 2],
        }
    }

    fn process(&mut self, samples: &mut [f64; 2]) {
        for (x, [d1, d2]) in samples.iter_mut().zip(&mut self.delay) {
            let y = self.b0 * *x + *d1;
            *d1 = self.b1 * (*x - y) + *d2;
            *d2 = self.b2 * *x - self.a2 * y;
            *x = y;
        }
    }
}

struct Bank {
    settings: Equalizer,
    gain: f64,
    filters: Vec<Band>,
}

impl Bank {
    fn new(rate: u32, settings: Equalizer) -> Self {
        let filters = FREQUENCIES
            .into_iter()
            .zip(settings.bands)
            .filter(|&(hz, db)| db != 0 && hz * 2 < rate)
            .map(|(hz, db)| Band::new(rate, hz, db))
            .collect();
        Self {
            settings,
            gain: 10_f64.powf(f64::from(settings.preamp) / 20.),
            filters,
        }
    }

    fn process(&mut self, input: Stereo) -> Stereo {
        let mut samples = input.map(|x| f64::from(x) * self.gain);
        for filter in &mut self.filters {
            filter.process(&mut samples);
        }
        samples.map(|x| x as f32)
    }
}

pub(super) struct Processor {
    rate: u32,
    target: Equalizer,
    active: Bank,
    transition: Option<(Bank, u32)>,
}

impl Processor {
    pub(super) fn new(rate: u32) -> Self {
        Self {
            rate,
            target: Equalizer::default(),
            active: Bank::new(rate, Equalizer::default()),
            transition: None,
        }
    }

    pub(super) fn set(&mut self, settings: Equalizer) {
        self.target = if settings.enabled {
            settings.validated()
        } else {
            Equalizer::default()
        };
    }

    pub(super) fn reset(&mut self) {
        self.transition = None;
        self.active = Bank::new(self.rate, self.target);
    }

    pub(super) fn process(&mut self, samples: &mut [Stereo]) {
        if samples.is_empty() {
            return;
        }
        if self.transition.is_none() && self.target != self.active.settings {
            self.transition = Some((Bank::new(self.rate, self.target), 0));
        }
        if self.transition.is_none() && !self.active.settings.enabled {
            return;
        }
        let fade = (self.rate / 100).max(1);
        for frame in samples {
            let input = *frame;
            *frame = self.active.process(input);
            if let Some((next, elapsed)) = &mut self.transition {
                *elapsed += 1;
                let t = *elapsed as f32 / fade as f32;
                for (sample, new) in frame.iter_mut().zip(next.process(input)) {
                    *sample += (new - *sample) * t;
                }
                if *elapsed == fade {
                    self.active = self.transition.take().unwrap().0;
                }
            }
        }
    }
}
