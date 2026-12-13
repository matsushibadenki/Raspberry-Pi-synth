//! Full-band streaming spectral noise suppression with linked stereo gains.

use crate::audio::{StereoFrame, StereoFrame64};
use piano_engine::loudness::fft;
use std::f64::consts::PI;

const POWER_FLOOR: f64 = 1e-30;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Profile {
    Adaptive,
    Learning,
    Calibrated,
}

/// Stateful mono or stereo noise suppressor at the input sample rate.
///
/// A frame has two channels. Duplicate mono samples in both channels. `process`
/// and `process_f64` accept arbitrary block sizes and use fixed storage.
pub struct NoiseSuppressor {
    window: Vec<f64>,
    re: Vec<f64>,
    im: Vec<f64>,
    previous: Vec<StereoFrame64>,
    input: Vec<StereoFrame64>,
    output: Vec<StereoFrame64>,
    overlap: Vec<StereoFrame64>,
    power: Vec<f64>,
    smoothed_power: Vec<f64>,
    noise: Vec<f64>,
    target: Vec<f64>,
    gains: Vec<f64>,
    floor_gain: f64,
    position: usize,
    has_previous: bool,
    hops: usize,
    learned_windows: u64,
    profile: Profile,
}

impl NoiseSuppressor {
    /// Prepares the window and buffers for a rate from 8 through 384 kHz.
    pub fn new(rate: u32, max_reduction_db: f64) -> Option<Self> {
        if !(8_000..=384_000).contains(&rate) || !(0.0..=36.0).contains(&max_reduction_db) {
            return None;
        }
        let size = (rate.div_ceil(50) as usize).next_power_of_two();
        let hop = size / 2;
        let bins = hop + 1;
        let window = (0..size)
            .map(|i| {
                let sine = (PI * (i as f64 + 0.5) / size as f64).sin();
                (0.5 * PI * sine * sine).sin()
            })
            .collect();
        Some(Self {
            window,
            re: vec![0.0; size],
            im: vec![0.0; size],
            previous: vec![[0.0; 2]; hop],
            input: vec![[0.0; 2]; hop],
            output: vec![[0.0; 2]; hop],
            overlap: vec![[0.0; 2]; hop],
            power: vec![0.0; bins],
            smoothed_power: vec![0.0; bins],
            noise: vec![0.0; bins],
            target: vec![1.0; bins],
            gains: vec![1.0; bins],
            floor_gain: 10.0_f64.powf(-max_reduction_db / 20.0),
            position: 0,
            has_previous: false,
            hops: 0,
            learned_windows: 0,
            profile: Profile::Adaptive,
        })
    }

    /// One complete analysis window, in frames at the input rate.
    pub fn latency_frames(&self) -> usize {
        self.window.len()
    }

    /// Starts a new noise profile. Feed only representative background noise
    /// through `process` or `process_f64` until `finish_calibration` is called.
    pub fn begin_calibration(&mut self) {
        self.reset();
        self.profile = Profile::Learning;
    }

    /// Keeps the measured spectrum and clears the audio delay. Requires one
    /// complete analysis window of reference noise. A short or silent
    /// reference falls back to adaptive estimation and returns false.
    pub fn finish_calibration(&mut self) -> bool {
        if self.profile != Profile::Learning {
            return false;
        }
        let usable =
            self.learned_windows > 0 && self.noise.iter().any(|&power| power > POWER_FLOOR);
        self.profile = if usable {
            Profile::Calibrated
        } else {
            Profile::Adaptive
        };
        if !usable {
            self.noise.fill(0.0);
        }
        self.clear_audio();
        usable
    }

    /// Clears stream history and the noise estimate.
    pub fn reset(&mut self) {
        self.clear_audio();
        self.profile = Profile::Adaptive;
        self.learned_windows = 0;
        self.noise.fill(0.0);
    }

    fn clear_audio(&mut self) {
        self.position = 0;
        self.has_previous = false;
        self.hops = 0;
        self.previous.fill([0.0; 2]);
        self.input.fill([0.0; 2]);
        self.output.fill([0.0; 2]);
        self.overlap.fill([0.0; 2]);
        self.smoothed_power.fill(0.0);
        self.gains.fill(1.0);
    }

    pub fn process(&mut self, frames: &mut [StereoFrame]) {
        for frame in frames {
            *frame = self.tick(frame.map(f64::from)).map(|sample| sample as f32);
        }
    }

    /// Processes normalized Float64 frames in place, including PCM32 decoded
    /// losslessly to Float64. Append `latency_frames()` zero frames to drain.
    pub fn process_f64(&mut self, frames: &mut [StereoFrame64]) {
        for frame in frames {
            *frame = self.tick(*frame);
        }
    }

    fn tick(&mut self, frame: StereoFrame64) -> StereoFrame64 {
        let value = if self.hops < 2 {
            [0.0; 2]
        } else {
            self.output[self.position]
        };
        // Audio is normalized. Bound a malformed input before squaring it.
        self.input[self.position] = frame.map(|sample| {
            if sample.is_finite() {
                sample.clamp(-16.0, 16.0)
            } else {
                0.0
            }
        });
        self.position += 1;
        if self.position == self.input.len() {
            self.render_hop();
            self.position = 0;
            self.has_previous = true;
            self.hops = (self.hops + 1).min(2);
            std::mem::swap(&mut self.previous, &mut self.input);
        }
        value
    }

    fn render_hop(&mut self) {
        let hop = self.input.len();
        let size = self.window.len();
        if self.profile == Profile::Learning && !self.has_previous {
            return;
        }

        // One complex FFT carries both real channels. Opposite bins recover
        // the summed channel power without discarding out-of-phase stereo.
        for (i, (frame, window)) in self
            .previous
            .iter()
            .chain(&self.input)
            .zip(&self.window)
            .enumerate()
        {
            self.re[i] = frame[0] * window;
            self.im[i] = frame[1] * window;
        }
        fft(&mut self.re, &mut self.im);
        let energy = |i: usize| self.re[i] * self.re[i] + self.im[i] * self.im[i];
        for (i, power) in self.power.iter_mut().enumerate() {
            let mirror = (size - i) & (size - 1);
            *power = 0.25 * (energy(i) + energy(mirror));
        }
        if self.profile == Profile::Learning {
            self.learned_windows += 1;
            let weight = (self.learned_windows as f64).recip();
            for (noise, &power) in self.noise.iter_mut().zip(&self.power) {
                *noise += weight * (power - *noise);
            }
            return;
        }

        self.update_gains();
        for i in 0..size {
            let gain = self.gains[i.min(size - i)];
            self.re[i] *= gain;
            self.im[i] *= -gain;
        }
        // IFFT by conjugation, followed by a second Vorbis window. Adjacent
        // squared windows add to one with a half-window hop.
        fft(&mut self.re, &mut self.im);
        let scale = (size as f64).recip();
        for i in 0..hop {
            let start = self.window[i] * scale;
            let end = self.window[i + hop] * scale;
            self.output[i] = [
                self.overlap[i][0] + self.re[i] * start,
                self.overlap[i][1] - self.im[i] * start,
            ];
            self.overlap[i] = [self.re[i + hop] * end, -self.im[i + hop] * end];
        }
    }

    fn update_gains(&mut self) {
        for (smoothed, &power) in self.smoothed_power.iter_mut().zip(&self.power) {
            *smoothed += 0.24 * (power - *smoothed);
        }
        let last = self.power.len() - 1;
        for i in 0..=last {
            let power = self.smoothed_power[i];
            if self.profile == Profile::Adaptive {
                // Distant neighbours limit the initial estimate in bins
                // occupied by narrow tones. Upward tracking pauses on peaks.
                let neighbours = 0.5
                    * (self.smoothed_power[i.saturating_sub(4)]
                        + self.smoothed_power[(i + 4).min(last)]);
                let estimate = power.min(1.6 * neighbours);
                let noise = &mut self.noise[i];
                let rate = if *noise <= POWER_FLOOR {
                    0.65
                } else if estimate < *noise {
                    0.05
                } else if estimate < 3.0 * *noise {
                    0.018
                } else {
                    0.001
                };
                *noise += rate * (estimate - *noise);
            }
            // Use fast evidence of new partials and a smoothed background
            // estimate so noise fluctuations do not open isolated bins.
            let observed = power.max(0.35 * self.power[i]);
            let remaining = 1.0 - 1.65 * self.noise[i] / observed.max(POWER_FLOOR);
            self.target[i] = remaining.max(self.floor_gain * self.floor_gain).sqrt();
        }
        for (i, gain) in self.gains.iter_mut().enumerate() {
            let target = 0.2 * self.target[i.saturating_sub(1)]
                + 0.6 * self.target[i]
                + 0.2 * self.target[(i + 1).min(last)];
            let rate = if target > *gain { 0.82 } else { 0.30 };
            *gain += rate * (target - *gain);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    fn noise(seed: &mut u32) -> f64 {
        *seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        2.0 * f64::from(*seed) / f64::from(u32::MAX) - 1.0
    }

    #[test]
    fn delayed_unity_is_exact_at_float_precision_and_chunk_independent() {
        for rate in [8_000, 44_100, 48_000, 384_000] {
            let mut engine = NoiseSuppressor::new(rate, 0.0).unwrap();
            let latency = engine.latency_frames();
            let mut seed = 3;
            let original: Vec<_> = (0..latency + 241)
                .map(|_| [noise(&mut seed) * 0.3, noise(&mut seed) * 0.2])
                .collect();
            let mut chunked = original.clone();
            chunked.resize(original.len() + latency, [0.0; 2]);
            let mut contiguous = chunked.clone();
            for chunk in chunked.chunks_mut(133) {
                engine.process_f64(chunk);
            }
            engine.reset();
            engine.process_f64(&mut contiguous);
            assert_eq!(chunked, contiguous);
            assert!(chunked[..latency].iter().all(|&frame| frame == [0.0; 2]));
            for (&actual, &expected) in chunked[latency..].iter().zip(&original) {
                assert!((actual[0] - expected[0]).abs() < 1e-10);
                assert!((actual[1] - expected[1]).abs() < 1e-10);
            }
        }
    }

    #[test]
    fn calibrated_noise_is_attenuated_without_narrowing_the_band() {
        for (rate, high_tone) in [(48_000, 18_000.0), (384_000, 72_000.0)] {
            let mut engine = NoiseSuppressor::new(rate, 24.0).unwrap();
            let latency = engine.latency_frames();
            let mut seed = 41;
            let background = |seed: &mut u32| noise(seed) * 0.037;
            let mut reference: Vec<_> = (0..rate / 4)
                .map(|_| {
                    let sample = background(&mut seed);
                    [sample, -sample]
                })
                .collect();
            engine.begin_calibration();
            engine.process_f64(&mut reference);
            assert!(engine.finish_calibration());

            let mut clean = Vec::new();
            let mut original_error = 0.0;
            let mut signal: Vec<_> = (0..rate / 4)
                .map(|i| {
                    let time = f64::from(i) / f64::from(rate);
                    let sample =
                        0.24 * (TAU * 437.5 * time).sin() + 0.16 * (TAU * high_tone * time).sin();
                    let background = background(&mut seed);
                    clean.push(sample);
                    if i as usize >= latency * 2 {
                        original_error += background * background;
                    }
                    [sample + background, -sample - background]
                })
                .collect();
            signal.resize(signal.len() + latency, [0.0; 2]);
            for block in signal.chunks_mut(513) {
                engine.process_f64(block);
            }
            let mut residual_error = 0.0;
            let mut clean_high = 0.0;
            let mut output_high = 0.0;
            for (i, (&expected, &actual)) in clean
                .iter()
                .zip(&signal[latency..])
                .enumerate()
                .skip(latency * 2)
            {
                assert!((actual[0] + actual[1]).abs() < 1e-10);
                let residual = expected - actual[0];
                residual_error += residual * residual;
                let basis = (TAU * high_tone * i as f64 / f64::from(rate)).sin();
                clean_high += expected * basis;
                output_high += actual[0] * basis;
            }
            let improvement_db = 10.0 * (original_error / residual_error).log10();
            assert!(improvement_db > 9.0, "{rate} Hz: {improvement_db:.2} dB");
            assert!((output_high / clean_high - 1.0).abs() < 0.04);
        }
    }
}
