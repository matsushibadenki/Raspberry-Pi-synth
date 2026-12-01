//! Time, Pedal and Studio delay modes from the Synth effects rack.

use super::tap_fade::TapFade;
use crate::{audio::StereoFrame, ramp::Ramp};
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
    line: Vec<StereoFrame>,
    cursor: usize,
    written: usize,
    kernel: &'static [[f32; TAPS]; PHASES + 1],
    delay: TapFade<f64>,
    smoothing: u32,
    rate: f64,
    wow: Ramp,
    phase: f64,
    phase_step: Ramp,
    grain: f64,
    mode: Mode,
    damping: Ramp,
    filtered: StereoFrame,
    envelope: f32,
    attack: f32,
    release: f32,
    feedback: Ramp,
    mix: Ramp,
}

impl Echo {
    pub(super) fn buffer_bytes(&self) -> usize {
        self.line.capacity() * size_of::<StereoFrame>()
    }

    pub(super) fn new(
        rate: u32,
        mode: Mode,
        [time, repeats, tone, modulation, mix]: [f32; 5],
    ) -> std::io::Result<Self> {
        let smoothing = rate.div_ceil(100);
        let rate = f64::from(rate);
        let delay = 0.025 * 80_f64.powf(time.into()) * rate;
        let depth = if mode == Mode::Tape { 0.004 } else { 0.0008 };
        let wow = depth * f64::from(modulation) * rate;
        let max_distance = if mode == Mode::Reverse {
            rate * 4.0
        } else {
            rate * (2.0 + depth)
        };
        let cutoff = 500.0 + f64::from(tone).powi(2) * 14_000.0;
        let damping = 1.0 - (-TAU * cutoff / rate).exp();
        Ok(Self {
            line: super::rack::buffer(max_distance.ceil() as usize + 2 * TAPS)?,
            cursor: 0,
            written: 0,
            kernel: KERNEL.get_or_init(make_kernel),
            delay: TapFade::new(delay),
            smoothing,
            rate,
            wow: Ramp::new(wow),
            phase: 0.0,
            phase_step: Ramp::new((0.15 + 1.4 * f64::from(modulation)) / rate),
            grain: 0.0,
            mode,
            damping: Ramp::new(if mode == Mode::Bucket {
                damping.min(0.12)
            } else {
                damping
            }),
            filtered: [0.0; 2],
            envelope: 0.0,
            attack: (1.0 - (-1.0 / (rate * 0.005)).exp()) as f32,
            release: (1.0 - (-1.0 / (rate * 0.25)).exp()) as f32,
            feedback: Ramp::new(
                f64::from(repeats) * if mode == Mode::Dynamic { 0.92 } else { 0.94 },
            ),
            mix: Ramp::new(mix.into()),
        })
    }

    pub(super) fn delay_time_ms(&self) -> Option<f64> {
        Some(self.delay.target * 1_000.0 / self.rate)
    }

    pub(super) fn set_time(&mut self, unit: f64) {
        self.delay.target = (0.025 + 1.975 * unit) * self.rate;
    }

    pub(super) fn set_mix(&mut self, unit: f64) {
        self.mix.set(unit, self.smoothing);
    }

    pub(super) fn retarget(&mut self, next: &Self, time_changed: bool, mix_changed: bool) {
        if time_changed {
            self.delay.target = next.delay.target;
        }
        if mix_changed {
            self.set_mix(next.mix.target);
        }
        for (current, next) in [
            (&mut self.wow, next.wow),
            (&mut self.phase_step, next.phase_step),
            (&mut self.damping, next.damping),
            (&mut self.feedback, next.feedback),
        ] {
            current.set(next.target, self.smoothing);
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
        let (delay, crossfade) = self.delay.tick(self.smoothing);
        let wow = self.wow.tick();
        let phase_step = self.phase_step.tick();
        let damping = self.damping.tick() as f32;
        let feedback = self.feedback.tick() as f32;
        let mix = self.mix.tick() as f32;
        let wet = if self.mode == Mode::Reverse {
            self.grain = (self.grain + delay.recip()).fract();
            let other = (self.grain + 0.5).fract();
            let window = (0.5 - 0.5 * (TAU * self.grain).cos()) as f32;
            let read = |delay| {
                super::rack::blend(
                    self.read(1.0 + other * delay * 2.0),
                    self.read(1.0 + self.grain * delay * 2.0),
                    window,
                )
            };
            let first = read(delay);
            crossfade.map_or(first, |(next, mix)| {
                super::rack::blend(first, read(next), mix)
            })
        } else {
            self.phase = (self.phase + phase_step).fract();
            let offset = if wow != 0.0 {
                wow * (TAU * self.phase).sin()
            } else {
                0.0
            };
            let first = self.read(delay + offset);
            crossfade.map_or(first, |(next, mix)| {
                super::rack::blend(first, self.read(next + offset), mix)
            })
        };
        for (state, sample) in self.filtered.iter_mut().zip(wet) {
            *state += (sample - *state) * damping;
        }
        let [l, r] = self.filtered;
        let [x, y] = frame;
        let mut feed = match self.mode {
            Mode::PingPong | Mode::Dynamic => [(x + y) * 0.5 + r * feedback, l * feedback],
            _ => [x + l * feedback, y + r * feedback],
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
        super::rack::blend(frame, wet, mix)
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
