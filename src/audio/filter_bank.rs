//! Sample-rate-aware, unity-peak band-pass filtering and envelope detection.

use super::one_pole_coefficient;
use std::f64::consts::{PI, TAU};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BandSpec {
    pub center_hz: f64,
    /// Difference between the two half-power frequencies in Hz.
    pub bandwidth_hz: f64,
}

pub(crate) fn valid_rate(rate: u32) -> bool {
    (8_000..=384_000).contains(&rate)
}

pub(crate) struct Bandpass<const CHANNELS: usize> {
    b0: f64,
    a1: f64,
    a2: f64,
    z1: [f64; CHANNELS],
    z2: [f64; CHANNELS],
}

impl<const CHANNELS: usize> Bandpass<CHANNELS> {
    pub(crate) fn new(rate: u32, band: BandSpec) -> Option<Self> {
        let fs = f64::from(rate);
        if !valid_rate(rate)
            || !(20.0..=fs * 0.45).contains(&band.center_hz)
            || !(5.0..=fs * 0.45).contains(&band.bandwidth_hz)
        {
            return None;
        }
        // In the unity-peak biquad the half-power frequencies are separated
        // by 2*atan(alpha) radians, so prewarp the requested digital width.
        let alpha = (PI * band.bandwidth_hz / fs).tan();
        let inverse = (1.0 + alpha).recip();
        Some(Self {
            b0: alpha * inverse,
            a1: -2.0 * (TAU * band.center_hz / fs).cos() * inverse,
            a2: (1.0 - alpha) * inverse,
            z1: [0.0; CHANNELS],
            z2: [0.0; CHANNELS],
        })
    }

    pub(crate) fn process(&mut self, input: [f64; CHANNELS]) -> [f64; CHANNELS] {
        std::array::from_fn(|i| {
            let feed = self.b0 * input[i];
            let output = feed + self.z1[i];
            self.z1[i] = self.z2[i] - self.a1 * output;
            self.z2[i] = -feed - self.a2 * output;
            output
        })
    }

    pub(crate) fn white_noise_power_gain(&self) -> f64 {
        self.b0
    }

    pub(crate) fn reset(&mut self) {
        self.z1.fill(0.0);
        self.z2.fill(0.0);
    }
}

/// Parallel band-pass filters with independent state for each input channel.
pub struct FilterBank<const CHANNELS: usize> {
    bands: Vec<Bandpass<CHANNELS>>,
}

impl<const CHANNELS: usize> FilterBank<CHANNELS> {
    pub fn new(rate: u32, bands: &[BandSpec]) -> Option<Self> {
        if bands.is_empty() || CHANNELS == 0 {
            return None;
        }
        Some(Self {
            bands: bands
                .iter()
                .map(|&band| Bandpass::new(rate, band))
                .collect::<Option<_>>()?,
        })
    }

    /// Writes one frame per band. On a length mismatch, leaves state intact.
    pub fn process_frame(
        &mut self,
        input: [f64; CHANNELS],
        output: &mut [[f64; CHANNELS]],
    ) -> bool {
        if output.len() != self.bands.len() {
            return false;
        }
        for (band, out) in self.bands.iter_mut().zip(output) {
            *out = band.process(input);
        }
        true
    }

    pub fn reset(&mut self) {
        for band in &mut self.bands {
            band.reset();
        }
    }
}

/// Full-wave level detector with separate one-pole attack and release.
pub struct EnvelopeFollower {
    attack: f64,
    release: f64,
    level: f64,
}

impl EnvelopeFollower {
    /// Times are in milliseconds. One time constant reaches 63.2% of a step.
    pub fn new(rate: u32, attack_ms: f64, release_ms: f64) -> Option<Self> {
        if !valid_rate(rate)
            || ![attack_ms, release_ms]
                .iter()
                .all(|ms| (0.0..=5_000.0).contains(ms))
        {
            return None;
        }
        let coefficient = |ms| one_pole_coefficient(f64::from(rate), ms);
        Some(Self {
            attack: coefficient(attack_ms),
            release: coefficient(release_ms),
            level: 0.0,
        })
    }

    pub fn process(&mut self, sample: f64) -> f64 {
        let target = sample.abs();
        let coefficient = if target > self.level {
            self.attack
        } else {
            self.release
        };
        self.level += coefficient * (target - self.level);
        if self.level < 1e-24 {
            self.level = 0.0;
        }
        self.level
    }

    pub fn reset(&mut self) {
        self.level = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn center_and_half_power_bandwidth_match_at_both_rates() {
        for rate in [48_000, 384_000] {
            let fs = f64::from(rate);
            let band = BandSpec {
                center_hz: 1_000.0,
                bandwidth_hz: 400.0,
            };
            let center = TAU * band.center_hz / fs;
            let half_width = PI * band.bandwidth_hz / fs;
            let midpoint = (center.cos() * half_width.cos()).acos();
            let mut filter = FilterBank::<1>::new(rate, &[band]).unwrap();
            for (omega, expected) in [
                (0.0, 0.0),
                (center, 1.0),
                (midpoint - half_width, std::f64::consts::FRAC_1_SQRT_2),
                (midpoint + half_width, std::f64::consts::FRAC_1_SQRT_2),
            ] {
                filter.reset();
                let mut response = [0.0_f64; 2];
                for n in 0..rate / 10 {
                    let mut bands = [[0.0]];
                    assert!(filter.process_frame([if n == 0 { 1.0 } else { 0.0 }], &mut bands));
                    let (sin, cos) = (omega * f64::from(n)).sin_cos();
                    response[0] += bands[0][0] * cos;
                    response[1] += bands[0][0] * sin;
                }
                assert!((response[0].hypot(response[1]) - expected).abs() < 1e-9);
            }
        }
    }

    #[test]
    fn attack_and_release_are_sample_rate_independent() {
        for rate in [48_000, 384_000] {
            let mut follower = EnvelopeFollower::new(rate, 5.0, 60.0).unwrap();
            let mut level = 0.0;
            for _ in 0..rate / 200 {
                level = follower.process(-1.0);
            }
            assert!((level - (1.0 - (-1.0_f64).exp())).abs() < 1e-10);
            let peak = level;
            for _ in 0..(rate * 60 / 1_000) {
                level = follower.process(0.0);
            }
            assert!((level - peak * (-1.0_f64).exp()).abs() < 1e-10);
        }
    }
}
