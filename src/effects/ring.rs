//! Polyphase oversampled ring modulator, adapted from Synth's RING / 102.

use crate::audio::StereoFrame;
use std::f64::consts::TAU;

pub(super) struct Ring {
    input: [StereoFrame; 32],
    output: [StereoFrame; 128],
    taps: [f32; 97],
    cursor_in: usize,
    cursor_out: usize,
    factor: usize,
    carrier: f64,
    lfo: f64,
    rate: f64,
    frequency: f64,
    lfo_step: f64,
    amount: f64,
    triangle: bool,
    drive: f32,
    normalization: f32,
    mix: f32,
}

impl Ring {
    pub(super) fn new(rate: u32, mode: u8, [freq, lfo, amount, drive, mix]: [f32; 5]) -> Self {
        let factor = if rate >= 176_400 { 2 } else { 4 };
        let half = 12 * factor;
        let cutoff = 0.45 / factor as f64;
        let mut taps = [0.0; 97];
        for (i, tap) in taps[..=2 * half].iter_mut().enumerate() {
            let x = i as f64 - half as f64;
            let sinc = if x == 0.0 {
                2.0 * cutoff
            } else {
                (TAU * cutoff * x).sin() / (std::f64::consts::PI * x)
            };
            let angle = std::f64::consts::PI * x / half as f64;
            *tap = (sinc * (0.42 + 0.5 * angle.cos() + 0.08 * (2.0 * angle).cos())) as f32;
        }
        let sum: f32 = taps.iter().sum();
        for tap in &mut taps {
            *tap /= sum;
        }
        let (min, max): (f64, f64) = if mode < 2 {
            (0.6, 80.0)
        } else {
            (30.0, 4_000.0)
        };
        let drive = 1.0 + 7.0 * drive;
        Self {
            input: [[0.0; 2]; 32],
            output: [[0.0; 2]; 128],
            taps,
            cursor_in: 0,
            cursor_out: 0,
            factor,
            carrier: 0.0,
            lfo: 0.0,
            rate: rate.into(),
            frequency: min * (max / min).powf(freq.into()),
            lfo_step: 0.1 * 250_f64.powf(lfo.into()) / f64::from(rate),
            amount: 2.0 * f64::from(amount),
            triangle: mode % 2 != 0,
            drive,
            normalization: drive.tanh().recip(),
            mix,
        }
    }

    pub(super) fn reset(&mut self) {
        self.input.fill([0.0; 2]);
        self.output.fill([0.0; 2]);
        self.cursor_in = 0;
        self.cursor_out = 0;
        self.carrier = 0.0;
        self.lfo = 0.0;
    }

    pub(super) fn process(&mut self, frame: StereoFrame) -> StereoFrame {
        if self.mix == 0.0 {
            return frame;
        }
        self.lfo = (self.lfo + self.lfo_step).fract();
        let lfo = if self.triangle {
            1.0 - 4.0 * (self.lfo - 0.5).abs()
        } else {
            (TAU * self.lfo).sin()
        };
        let hz = (self.frequency * (self.amount * lfo).exp2()).min(self.rate * 0.4);
        let step = hz / (self.rate * self.factor as f64);
        self.cursor_in = (self.cursor_in + 1) & 31;
        self.input[self.cursor_in] = frame;
        let half = 12 * self.factor;
        for phase in 0..self.factor {
            let mut up = [0.0; 2];
            for (age, i) in (phase..=2 * half).step_by(self.factor).enumerate() {
                let tap = self.taps[i] * self.factor as f32;
                let input = self.input[self.cursor_in.wrapping_sub(age) & 31];
                up[0] += tap * input[0];
                up[1] += tap * input[1];
            }
            self.carrier = (self.carrier + step).fract();
            let carrier = (TAU * self.carrier).sin() as f32 * self.normalization;
            self.cursor_out = (self.cursor_out + 1) & 127;
            self.output[self.cursor_out] = up.map(|sample| (sample * self.drive).tanh() * carrier);
        }

        let grid = self.cursor_out.wrapping_sub(self.factor - 1);
        let center = self.output[grid.wrapping_sub(half) & 127];
        let mut wet = center.map(|sample| sample * self.taps[half]);
        for i in 0..half {
            let a = self.output[grid.wrapping_sub(i) & 127];
            let b = self.output[grid.wrapping_sub(2 * half - i) & 127];
            wet[0] += self.taps[i] * (a[0] + b[0]);
            wet[1] += self.taps[i] * (a[1] + b[1]);
        }
        let dry = self.input[self.cursor_in.wrapping_sub(24) & 31];
        super::rack::blend(dry, wet, self.mix)
    }
}
