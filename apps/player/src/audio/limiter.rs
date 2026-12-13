//! Linked sample-peak limiter. No lookahead: the peak itself must be reduced
//! before it reaches the device, without delaying the audio clock.
use super::Stereo;

pub(super) struct Limiter {
    gain: f32,
    hold: u32,
    hold_frames: u32,
    release: f32,
}

impl Limiter {
    pub fn new(rate: u32) -> Self {
        Self {
            gain: 1.,
            hold: 0,
            // The two peaks of a 20 Hz sine are 25 ms apart.
            hold_frames: rate.div_ceil(40),
            // Recover 6 dB (approximately a doubling) per 100 ms.
            release: 2.0_f32.powf(10. / rate.max(1) as f32),
        }
    }

    pub fn reset(&mut self) {
        self.gain = 1.;
        self.hold = 0;
    }

    pub fn apply(&mut self, samples: Stereo) -> Stereo {
        let peak = samples[0].abs().max(samples[1].abs());
        if !samples[0].is_finite() || !samples[1].is_finite() {
            return [0.; 2];
        }
        if self.hold > 0 {
            self.hold -= 1;
        } else if self.gain < 1. {
            self.gain = (self.gain * self.release).min(1.);
        }
        if peak > 1. && peak * self.gain >= 1. {
            self.gain = peak.recip();
            self.hold = self.hold_frames;
        }
        samples.map(|s| s * self.gain)
    }
}

#[test]
fn attack_hold_and_release_follow_device_time() {
    for rate in [44100, 48000, 96000] {
        let mut limiter = Limiter::new(rate);
        assert_eq!(limiter.apply([0.25, -0.5]), [0.25, -0.5]);
        assert_eq!(limiter.apply([2., -4.]), [0.5, -1.]);
        for _ in 0..rate.div_ceil(40) {
            assert_eq!(limiter.apply([0.5, -0.25]), [0.125, -0.0625]);
        }
        let mut previous = 0.125;
        for _ in 0..rate / 10 {
            let [left, right] = limiter.apply([0.5, -0.25]);
            assert!(left > previous && left - previous < 0.0001);
            assert_eq!(left, -2. * right);
            previous = left;
        }
        assert!((previous - 0.25).abs() < 0.001);
        assert_eq!(limiter.apply([f32::INFINITY, 0.]), [0.; 2]);
        limiter.reset();
        assert_eq!(limiter.apply([0.75, 0.]), [0.75, 0.]);
    }
}
