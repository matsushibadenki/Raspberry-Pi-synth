//! Three stereo peaking sections following the instrument's pickup voicing.
//! Coefficients follow the Audio EQ Cookbook (https://www.w3.org/TR/audio-eq-cookbook/).

const FLAT: [f64; 5] = [1.0, 0.0, 0.0, 0.0, 0.0];

fn is_flat([b0, b1, b2, a1, a2]: [f64; 5]) -> bool {
    b0 == 1.0 && b1 == a1 && b2 == a2
}

struct Band {
    current: [f64; 5],
    target: [f64; 5],
    step: [f64; 5],
    remaining: usize,
    channels: [[f64; 2]; 2],
}

impl Default for Band {
    fn default() -> Self {
        Self {
            current: FLAT,
            target: FLAT,
            step: [0.0; 5],
            remaining: 0,
            channels: [[0.0; 2]; 2],
        }
    }
}

impl Band {
    fn set(&mut self, target: [f64; 5], frames: usize) {
        if self.target == target {
            return;
        }
        self.target = target;
        self.remaining = frames;
        if frames == 0 {
            self.reset();
        } else {
            // The stable region for a real second-order denominator is
            // convex, so this interpolation keeps both poles inside the unit circle.
            self.step = std::array::from_fn(|i| (target[i] - self.current[i]) / frames as f64);
        }
    }

    fn reset(&mut self) {
        self.current = self.target;
        self.remaining = 0;
        self.channels = [[0.0; 2]; 2];
    }

    fn process(&mut self, stereo: &mut [f64; 2]) {
        if self.remaining > 0 {
            self.remaining -= 1;
            if self.remaining == 0 {
                self.current = self.target;
                if is_flat(self.target) {
                    self.channels = [[0.0; 2]; 2];
                }
            } else {
                for (coefficient, step) in self.current.iter_mut().zip(self.step) {
                    *coefficient += step;
                }
            }
        }
        if self.remaining == 0 && is_flat(self.current) {
            return;
        }
        let [b0, b1, b2, a1, a2] = self.current;
        for (sample, [z1, z2]) in stereo.iter_mut().zip(&mut self.channels) {
            let input = *sample;
            let output = b0 * input + *z1;
            *z1 = b1 * input - a1 * output + *z2;
            *z2 = b2 * input - a2 * output;
            *sample = output;
        }
    }
}

#[derive(Default)]
pub(crate) struct Equalizer {
    bands: [Band; 3],
}

impl Equalizer {
    pub(crate) fn set(&mut self, band: usize, fs: f64, hz: f64, db: f64, q: f64, frames: usize) {
        let frequency = hz.clamp(20.0, 0.45 * fs);
        let gain = 10.0_f64.powf(db.clamp(-6.0, 6.0) / 40.0);
        let omega = std::f64::consts::TAU * frequency / fs;
        let (sin, cos) = omega.sin_cos();
        let alpha = sin / (2.0 * q.clamp(0.25, 4.0));
        let a0 = 1.0 + alpha / gain;
        let edge = -2.0 * cos / a0;
        // At zero gain keep the pole pair during a ramp so a narrow
        // band fades out without sweeping across the spectrum.
        let target = [
            (1.0 + alpha * gain) / a0,
            edge,
            (1.0 - alpha * gain) / a0,
            edge,
            (1.0 - alpha / gain) / a0,
        ];
        self.bands[band].set(target, frames);
    }

    pub(crate) fn reset(&mut self) {
        for band in &mut self.bands {
            band.reset();
        }
    }

    pub(crate) fn process(&mut self, left: f32, right: f32) -> [f32; 2] {
        let mut stereo = [f64::from(left), f64::from(right)];
        for band in &mut self.bands {
            band.process(&mut stereo);
        }
        stereo.map(|sample| sample as f32)
    }

    #[cfg(test)]
    pub(crate) fn target(&self, band: usize) -> [f64; 5] {
        self.bands[band].target
    }
}

#[cfg(test)]
mod tests {
    use super::Equalizer;
    use std::f64::consts::TAU;

    fn gain_at(fs: f64, center: f64, db: f64, q: f64, frequency: f64) -> f64 {
        let mut eq = Equalizer::default();
        eq.set(0, fs, center, db, q, 0);
        let mut input_energy = 0.0;
        let mut output_energy = 0.0;
        for frame in 0..fs as usize {
            let input = (TAU * frequency * frame as f64 / fs).sin() as f32;
            let [left, right] = eq.process(input, -input);
            assert_eq!(left, -right);
            if frame >= fs as usize / 2 {
                input_energy += f64::from(input).powi(2);
                output_energy += f64::from(left).powi(2);
            }
        }
        10.0 * (output_energy / input_energy).log10()
    }

    #[test]
    fn peaking_filters_reach_the_selected_gain_and_bandwidth() {
        for fs in [44_100.0, 48_000.0, 96_000.0] {
            for (center, db) in [(120.0, 2.4), (500.0, 1.8), (4500.0, -6.0), (16200.0, 6.0)] {
                assert!((gain_at(fs, center, db, 1.0, center) - db).abs() < 0.01);
            }
            let broad = gain_at(fs, 500.0, 6.0, 0.25, 250.0);
            let narrow = gain_at(fs, 500.0, 6.0, 4.0, 250.0);
            assert!(broad > 4.0 && narrow < 0.3);
        }
    }

    #[test]
    fn eq_automation_is_bounded_and_settles_to_exact_bypass() {
        let fs = 48_000.0;
        let mut eq = Equalizer::default();
        for frame in 0..48_000 {
            if frame % 240 == 0 {
                let (hz, db, q) = match frame / 240 % 4 {
                    0 => (30.0, 6.0, 4.0),
                    1 => (480.0, -6.0, 0.25),
                    2 => (100.0, 6.0, 0.25),
                    _ => (120.0, 0.0, 1.0),
                };
                eq.set(0, fs, hz, db, q, 960);
            }
            let input = (TAU * 120.0 * frame as f64 / fs).sin() as f32 * 0.1;
            let [left, right] = eq.process(input, 0.0);
            assert!(left.abs() < 0.3);
            assert_eq!(right, 0.0);
        }
        eq.set(0, fs, 120.0, 0.0, 1.0, 960);
        for _ in 0..960 {
            eq.process(0.25, -0.125);
        }
        assert_eq!(eq.process(0.25, -0.125), [0.25, -0.125]);
    }
}
