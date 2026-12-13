use super::Stereo;

#[derive(Debug, Clone, Copy, Default, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) enum Channels {
    #[default]
    Stereo,
    Mono,
    Left,
    Right,
    Swap,
}

#[derive(Debug, Clone, Copy, Default, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Mix {
    pub channels: Channels,
    pub balance: i8,
}

impl Mix {
    pub fn validated(mut self) -> Self {
        self.balance = self.balance.clamp(-100, 100);
        self
    }

    // Row-major stereo matrix. Balance attenuates one side without boosting the other.
    fn matrix(self) -> [f32; 4] {
        let b = f32::from(self.validated().balance) / 100.;
        let l = 1. - b.max(0.);
        let r = 1. + b.min(0.);
        match self.channels {
            Channels::Stereo => [l, 0., 0., r],
            Channels::Mono => [l * 0.5, l * 0.5, r * 0.5, r * 0.5],
            Channels::Left => [l, 0., r, 0.],
            Channels::Right => [0., l, 0., r],
            Channels::Swap => [0., l, r, 0.],
        }
    }
}

pub(super) struct Mixer {
    current: [f32; 4],
    target: [f32; 4],
    step: [f32; 4],
    remaining: u32,
}

impl Default for Mixer {
    fn default() -> Self {
        let current = Mix::default().matrix();
        Self {
            current,
            target: current,
            step: [0.; 4],
            remaining: 0,
        }
    }
}

impl Mixer {
    pub fn set(&mut self, mix: Mix, frames: u32) {
        self.target = mix.matrix();
        self.remaining = frames;
        if frames == 0 {
            self.current = self.target;
        } else {
            self.step = std::array::from_fn(|i| (self.target[i] - self.current[i]) / frames as f32);
        }
    }

    pub fn apply(&mut self, input: Stereo) -> Stereo {
        if self.remaining > 0 {
            self.remaining -= 1;
            if self.remaining == 0 {
                self.current = self.target;
            } else {
                for (v, delta) in self.current.iter_mut().zip(self.step) {
                    *v += delta;
                }
            }
        }
        let [a, b, c, d] = self.current;
        let [l, r] = input;
        [a * l + b * r, c * l + d * r]
    }
}
