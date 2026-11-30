//! Time, Pedal and Studio delay modes from the Synth effects rack.

use crate::audio::StereoFrame;
use std::{
    f64::consts::{PI, TAU},
    sync::OnceLock,
};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Mode {
    Digital,
    Tape,
    Bucket,
    PingPong,
    Reverse,
    Dynamic,
}

const TAPS: usize = 16;
const PHASES: usize = 64;
static KERNEL: OnceLock<[[f32; TAPS]; PHASES + 1]> = OnceLock::new();

pub(super) struct Echo {
    line: Box<[StereoFrame]>,
    cursor: usize,
    written: usize,
    kernel: &'static [[f32; TAPS]; PHASES + 1],
    delay: f64,
    wow: f64,
    phase: f64,
    phase_step: f64,
    grain: f64,
    mode: Mode,
    damping: f32,
    filtered: StereoFrame,
    envelope: f32,
    attack: f32,
    release: f32,
    feedback: f32,
    mix: f32,
}

impl Echo {
    pub(super) fn new(
        rate: u32,
        mode: Mode,
        [time, repeats, tone, modulation, mix]: [f32; 5],
    ) -> Self {
        let rate = f64::from(rate);
        let delay = 0.025 * 80_f64.powf(time.into()) * rate;
        let depth = if mode == Mode::Tape { 0.004 } else { 0.0008 };
        let wow = depth * f64::from(modulation) * rate;
        let max_distance = if mode == Mode::Reverse {
            delay * 2.0
        } else {
            delay + wow
        };
        let cutoff = 500.0 + f64::from(tone).powi(2) * 14_000.0;
        let damping = 1.0 - (-TAU * cutoff / rate).exp();
        Self {
            line: vec![[0.0; 2]; max_distance.ceil() as usize + 2 * TAPS].into_boxed_slice(),
            cursor: 0,
            written: 0,
            kernel: KERNEL.get_or_init(make_kernel),
            delay,
            wow,
            phase: 0.0,
            phase_step: (0.15 + 1.4 * f64::from(modulation)) / rate,
            grain: 0.0,
            mode,
            damping: if mode == Mode::Bucket {
                damping.min(0.12)
            } else {
                damping
            } as f32,
            filtered: [0.0; 2],
            envelope: 0.0,
            attack: (1.0 - (-1.0 / (rate * 0.005)).exp()) as f32,
            release: (1.0 - (-1.0 / (rate * 0.25)).exp()) as f32,
            feedback: repeats * if mode == Mode::Dynamic { 0.92 } else { 0.94 },
            mix,
        }
    }

    pub(super) fn reset(&mut self) {
        self.written = 0;
        self.phase = 0.0;
        self.grain = 0.0;
        self.filtered = [0.0; 2];
        self.envelope = 0.0;
    }

    pub(super) fn process(&mut self, frame: StereoFrame) -> StereoFrame {
        if self.mix == 0.0 {
            return frame;
        }
        let wet = if self.mode == Mode::Reverse {
            self.grain = (self.grain + self.delay.recip()).fract();
            let other = (self.grain + 0.5).fract();
            let window = (0.5 - 0.5 * (TAU * self.grain).cos()) as f32;
            let a = self.read(1.0 + self.grain * self.delay * 2.0);
            let b = self.read(1.0 + other * self.delay * 2.0);
            super::rack::blend(b, a, window)
        } else {
            self.phase = (self.phase + self.phase_step).fract();
            self.read(self.delay + self.wow * (TAU * self.phase).sin())
        };
        for (state, sample) in self.filtered.iter_mut().zip(wet) {
            *state += (sample - *state) * self.damping;
        }
        let [l, r] = self.filtered;
        let [x, y] = frame;
        let mut feed = match self.mode {
            Mode::PingPong | Mode::Dynamic => {
                [(x + y) * 0.5 + r * self.feedback, l * self.feedback]
            }
            _ => [x + l * self.feedback, y + r * self.feedback],
        };
        if matches!(self.mode, Mode::Tape | Mode::Bucket) {
            feed = feed.map(|sample| (sample * 1.2).tanh() / 1.2);
        }
        self.line[self.cursor] = feed;
        self.cursor += 1;
        if self.cursor == self.line.len() {
            self.cursor = 0;
        }
        self.written = (self.written + 1).min(self.line.len());

        let wet = if self.mode == Mode::Dynamic {
            let level = x.abs().max(y.abs());
            let step = if level > self.envelope {
                self.attack
            } else {
                self.release
            };
            self.envelope += (level - self.envelope) * step;
            self.filtered
                .map(|sample| sample / (1.0 + 12.0 * self.envelope))
        } else {
            self.filtered
        };
        super::rack::blend(frame, wet, self.mix)
    }

    fn read(&self, delay: f64) -> StereoFrame {
        let delay = delay.max((TAPS / 2 + 1) as f64);
        let whole = delay as usize;
        let position = (delay.fract() * PHASES as f64) as f32;
        let p = (position as usize).min(PHASES - 1);
        let fraction = position - p as f32;
        let start = whole - (TAPS / 2 - 1);
        if start > self.written {
            return [0.0; 2];
        }
        let mut index = if start <= self.cursor {
            self.cursor - start
        } else {
            self.cursor + self.line.len() - start
        };
        let mut out = [0.0; 2];
        for tap in 0..TAPS.min(self.written - start + 1) {
            let a = self.kernel[p][tap];
            let coeff = a + fraction * (self.kernel[p + 1][tap] - a);
            let frame = self.line[index];
            out[0] += coeff * frame[0];
            out[1] += coeff * frame[1];
            index = if index == 0 {
                self.line.len() - 1
            } else {
                index - 1
            };
        }
        out
    }
}

fn make_kernel() -> [[f32; TAPS]; PHASES + 1] {
    // Read speeds in these bounded modulation modes stay near unity. The
    // transition band leaves headroom for tape wow and reverse grain reads.
    std::array::from_fn(|phase| {
        let fraction = phase as f64 / PHASES as f64;
        let mut taps = std::array::from_fn(|tap| {
            let x = tap as f64 - (TAPS / 2 - 1) as f64 - fraction;
            let angle = PI * x / (TAPS / 2) as f64;
            let window = 0.42 + 0.5 * angle.cos() + 0.08 * (2.0 * angle).cos();
            let sinc = if x.abs() < 1e-12 {
                0.86
            } else {
                (PI * 0.86 * x).sin() / (PI * x)
            };
            (window * sinc) as f32
        });
        let gain: f32 = taps.iter().sum();
        for tap in &mut taps {
            *tap /= gain;
        }
        taps
    })
}
