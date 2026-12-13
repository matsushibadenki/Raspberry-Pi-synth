//! Fixed-ratio band-limited resampling for streamed mono PCM.

use std::f64::consts::PI;

const PHASES: usize = 128;

pub struct MonoResampler {
    source_rate: u32,
    output_rate: u32,
    phase: u32,
    cursor: usize,
    taps: usize,
    history: Vec<f32>,
    kernels: Vec<f32>,
}

impl MonoResampler {
    pub fn new(source_rate: u32, output_rate: u32) -> Option<Self> {
        if ![source_rate, output_rate]
            .iter()
            .all(|rate| (8_000..=384_000).contains(rate))
        {
            return None;
        }
        let step = f64::from(source_rate) / f64::from(output_rate);
        let taps = if source_rate == output_rate {
            0
        } else {
            32 * step.ceil().max(1.0) as usize
        };
        let cutoff = 0.9 / step.max(1.0);
        let mut kernels = vec![0.0; PHASES * taps];
        if taps > 0 {
            let half = (taps / 2) as f64;
            for (phase, row) in kernels.chunks_exact_mut(taps).enumerate() {
                let fraction = phase as f64 / PHASES as f64;
                for (i, value) in row.iter_mut().enumerate() {
                    let distance = i as f64 - (half - 1.0) - fraction;
                    let angle = PI * cutoff * distance;
                    let sinc = if angle == 0.0 {
                        1.0
                    } else {
                        angle.sin() / angle
                    };
                    let window_angle = PI * distance / half;
                    let window =
                        0.42 + 0.5 * window_angle.cos() + 0.08 * (2.0 * window_angle).cos();
                    *value = (sinc * window) as f32;
                }
                let sum: f32 = row.iter().sum();
                for sample in row {
                    *sample /= sum;
                }
            }
        }
        Some(Self {
            source_rate,
            output_rate,
            phase: 0,
            cursor: 0,
            taps,
            history: vec![0.0; 2 * taps],
            kernels,
        })
    }

    /// Filter delay in source frames, before any external buffering.
    pub fn latency_frames(&self) -> usize {
        self.taps / 2
    }

    /// Append at most ceil(output_rate/source_rate) frames per input sample.
    /// The caller can reserve that storage once before streaming.
    pub fn process(&mut self, input: &[f32], output: &mut Vec<f32>) {
        if self.taps == 0 {
            output.extend_from_slice(input);
            return;
        }
        for &sample in input {
            let cursor = self.cursor;
            self.history[cursor] = sample;
            self.history[cursor + self.taps] = sample;
            self.cursor = (cursor + 1) % self.taps;
            let history = &self.history[self.cursor..self.cursor + self.taps];
            while self.phase < self.output_rate {
                let phase = self.phase as usize * PHASES / self.output_rate as usize;
                let kernel = &self.kernels[phase * self.taps..(phase + 1) * self.taps];
                output.push(
                    history
                        .iter()
                        .zip(kernel)
                        .map(|(sample, weight)| sample * weight)
                        .sum(),
                );
                self.phase += self.source_rate;
            }
            self.phase -= self.output_rate;
        }
    }

    pub fn reset(&mut self) {
        self.history.fill(0.0);
        self.cursor = 0;
        self.phase = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    #[test]
    fn fractional_rate_conversion_is_independent_of_input_block_sizes() {
        let mut resample = MonoResampler::new(44_100, 384_000).unwrap();
        let input: Vec<_> = (0..4_410)
            .map(|i| (TAU * 1_200.0 * f64::from(i) / 44_100.0).sin() as f32)
            .collect();
        let mut whole = Vec::new();
        resample.process(&input, &mut whole);
        assert_eq!(whole.len(), 38_400);
        resample.reset();
        let mut streamed = Vec::new();
        for block in input.chunks(113) {
            resample.process(block, &mut streamed);
        }
        assert_eq!(whole, streamed);

        let mut interpolation = MonoResampler::new(48_000, 384_000).unwrap();
        let mut impulse = [0.0; 64];
        impulse[0] = 1.0;
        let mut output = Vec::new();
        interpolation.process(&impulse, &mut output);
        let peak = output
            .iter()
            .enumerate()
            .max_by(|(_, a), (_, b)| a.abs().total_cmp(&b.abs()))
            .unwrap()
            .0;
        assert_eq!(peak, 8 * interpolation.latency_frames());
    }

    #[test]
    fn downsampling_keeps_voice_band_and_rejects_aliases() {
        let mut resample = MonoResampler::new(384_000, 48_000).unwrap();
        for frequency in [5_000.0, 70_000.0] {
            let input: Vec<_> = (0..38_400)
                .map(|i| (TAU * frequency * f64::from(i) / 384_000.0).sin() as f32)
                .collect();
            let mut output = Vec::new();
            resample.process(&input, &mut output);
            let steady = &output[480..];
            let rms = (steady.iter().map(|&x| f64::from(x).powi(2)).sum::<f64>()
                / steady.len() as f64)
                .sqrt();
            if frequency < 20_000.0 {
                assert!(
                    (rms - std::f64::consts::FRAC_1_SQRT_2).abs() < 0.01,
                    "{rms}"
                );
            } else {
                assert!(rms < 0.001, "{rms}");
            }
            resample.reset();
        }
    }
}
