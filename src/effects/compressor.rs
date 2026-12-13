//! Stereo-linked feed-forward dynamics with a decibel-domain gain envelope.

use crate::audio::{StereoFrame, one_pole_coefficient};
use serde::{Deserialize, Serialize};
use std::f64::consts::{LOG2_10, PI};

const SILENT_POWER: f64 = 1e-20;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CompressorDetector {
    #[default]
    Peak,
    Rms,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct CompressorSettings {
    pub threshold_db: f64,
    pub ratio: f64,
    pub knee_db: f64,
    pub attack_ms: f64,
    pub release_ms: f64,
    pub detector: CompressorDetector,
    pub rms_ms: f64,
    pub sidechain_hp_hz: f64,
    pub makeup_db: f64,
    pub mix: f64,
}

impl Default for CompressorSettings {
    fn default() -> Self {
        Self {
            threshold_db: -18.0,
            ratio: 4.0,
            knee_db: 6.0,
            attack_ms: 3.0,
            release_ms: 80.0,
            detector: CompressorDetector::Peak,
            rms_ms: 10.0,
            sidechain_hp_hz: 0.0,
            makeup_db: 0.0,
            mix: 1.0,
        }
    }
}

impl CompressorSettings {
    pub fn is_valid(self) -> bool {
        (-60.0..=0.0).contains(&self.threshold_db)
            && (1.0..=40.0).contains(&self.ratio)
            && (0.0..=24.0).contains(&self.knee_db)
            && (0.0..=200.0).contains(&self.attack_ms)
            && (1.0..=2_000.0).contains(&self.release_ms)
            && (1.0..=100.0).contains(&self.rms_ms)
            && (0.0..=300.0).contains(&self.sidechain_hp_hz)
            && (-24.0..=24.0).contains(&self.makeup_db)
            && (0.0..=1.0).contains(&self.mix)
    }
}

/// Stereo-linked compressor with sample-wise attack and release and no lookahead latency.
pub struct StereoCompressor {
    settings: CompressorSettings,
    knee_start_power: f64,
    reduction_slope: f64,
    attack: f64,
    release: f64,
    rms_coefficient: f64,
    high_pass: f64,
    makeup: f64,
    detector_memory: [f64; 2],
    rms_power: [f64; 2],
    reduction_db: f64,
}

impl StereoCompressor {
    pub fn new(rate: u32, threshold_db: f64) -> Option<Self> {
        Self::with_settings(
            rate,
            CompressorSettings {
                threshold_db,
                ..CompressorSettings::default()
            },
        )
    }

    pub fn with_settings(rate: u32, settings: CompressorSettings) -> Option<Self> {
        if !(1..=384_000).contains(&rate) || !settings.is_valid() {
            return None;
        }
        let rate = f64::from(rate);
        let coefficient = |ms| one_pole_coefficient(rate, ms);
        let warped = (PI * settings.sidechain_hp_hz.min(rate * 0.45) / rate).tan();
        Some(Self {
            settings,
            knee_start_power: 10_f64.powf((settings.threshold_db - settings.knee_db * 0.5) / 10.0),
            reduction_slope: 1.0 - settings.ratio.recip(),
            attack: coefficient(settings.attack_ms),
            release: coefficient(settings.release_ms),
            rms_coefficient: coefficient(settings.rms_ms),
            high_pass: warped / (1.0 + warped),
            makeup: db_to_gain(settings.makeup_db),
            detector_memory: [0.0; 2],
            rms_power: [0.0; 2],
            reduction_db: 0.0,
        })
    }

    pub fn gain_reduction_db(&self) -> f64 {
        self.reduction_db
    }

    fn detect(&mut self, mut samples: [f64; 2]) -> f64 {
        if self.high_pass > 0.0 {
            for (sample, memory) in samples.iter_mut().zip(&mut self.detector_memory) {
                let error = *sample - *memory;
                let delta = self.high_pass * error;
                *memory += 2.0 * delta;
                *sample = error - delta;
            }
        }
        let mut power = samples.map(|sample| sample * sample);
        if self.settings.detector == CompressorDetector::Rms {
            for (instant, average) in power.iter_mut().zip(&mut self.rms_power) {
                *average += self.rms_coefficient * (*instant - *average);
                *instant = *average;
            }
        }
        power[0].max(power[1])
    }

    fn reduce(&mut self, power: f64) {
        let mut target = 0.0;
        if power > self.knee_start_power && self.reduction_slope > 0.0 {
            let over = 10.0 * power.log10() - self.settings.threshold_db;
            let half_knee = 0.5 * self.settings.knee_db;
            let bend = if over < half_knee {
                let into_knee = over + half_knee;
                into_knee * into_knee / (2.0 * self.settings.knee_db)
            } else {
                over
            };
            target = self.reduction_slope * bend;
        }

        let coefficient = if target > self.reduction_db {
            self.attack
        } else {
            self.release
        };
        self.reduction_db += coefficient * (target - self.reduction_db);
        if self.reduction_db < 1e-12 {
            self.reduction_db = 0.0;
        }
    }

    pub fn process(&mut self, frames: &mut [StereoFrame]) {
        for frame in frames {
            let samples = frame.map(|sample| {
                if sample.is_finite() {
                    f64::from(sample)
                } else {
                    0.0
                }
            });
            let power = self.detect(samples);
            self.reduce(power);
            let compressed_gain = if self.reduction_db == 0.0 {
                self.makeup
            } else {
                self.makeup * db_to_gain(-self.reduction_db)
            };
            let gain = (1.0 - self.settings.mix) + self.settings.mix * compressed_gain;
            *frame = samples.map(|sample| {
                (sample * gain).clamp(-f64::from(f32::MAX), f64::from(f32::MAX)) as f32
            });
        }
    }

    pub fn reset(&mut self) {
        self.detector_memory.fill(0.0);
        self.rms_power.fill(0.0);
        self.reduction_db = 0.0;
    }

    pub fn advance_silence(&mut self, mut frames: usize) {
        while frames != 0
            && (self.rms_power.iter().any(|&power| power > SILENT_POWER)
                || self
                    .detector_memory
                    .iter()
                    .any(|&sample| sample * sample > SILENT_POWER))
        {
            let power = self.detect([0.0; 2]);
            self.reduce(power);
            frames -= 1;
        }
        if frames != 0 {
            self.detector_memory.fill(0.0);
            self.rms_power.fill(0.0);
            if self.reduction_db != 0.0 {
                self.reduction_db *= (1.0 - self.release).powf(frames as f64);
                if self.reduction_db < 1e-12 {
                    self.reduction_db = 0.0;
                }
            }
        }
    }
}

fn db_to_gain(db: f64) -> f64 {
    (db * (LOG2_10 / 20.0)).exp2()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn soft_knee_ratio_and_stereo_link_match_the_decibel_curve() {
        for rate in [48_000, 384_000] {
            let settings = CompressorSettings {
                threshold_db: -20.0,
                attack_ms: 0.0,
                ..CompressorSettings::default()
            };
            let mut compressor = StereoCompressor::with_settings(rate, settings).unwrap();
            let mut frame = [[1.0, 0.25]];
            compressor.process(&mut frame);
            assert_eq!(compressor.gain_reduction_db(), 15.0);
            assert!((f64::from(frame[0][0]) - db_to_gain(-15.0)).abs() < 1e-8);
            assert_eq!(frame[0][1], frame[0][0] * 0.25);

            compressor.reset();
            let mut knee = [[0.1, 0.1]];
            compressor.process(&mut knee);
            assert!((compressor.gain_reduction_db() - 0.5625).abs() < 1e-6);
        }
    }

    #[test]
    fn attack_and_release_preserve_their_durations_across_sample_rates() {
        for rate in [48_000, 384_000] {
            let settings = CompressorSettings {
                attack_ms: 10.0,
                release_ms: 50.0,
                ..CompressorSettings::default()
            };
            let mut compressor = StereoCompressor::with_settings(rate, settings).unwrap();
            compressor.process(&mut vec![[1.0, 0.5]; rate as usize / 100]);
            let after_attack = compressor.gain_reduction_db();
            assert!((after_attack - 13.5 * (1.0 - (-1.0_f64).exp())).abs() < 1e-10);
            compressor.advance_silence(rate as usize / 20);
            assert!(
                (compressor.gain_reduction_db() - after_attack * (-1.0_f64).exp()).abs() < 1e-10
            );
        }
    }

    #[test]
    fn rms_and_sidechain_filter_preserve_transients_and_handle_silence() {
        let rate = 384_000;
        let settings = CompressorSettings {
            attack_ms: 0.0,
            release_ms: 10.0,
            detector: CompressorDetector::Rms,
            sidechain_hp_hz: 100.0,
            ..CompressorSettings::default()
        };
        let mut compressor = StereoCompressor::with_settings(rate, settings).unwrap();
        let mut impulse = [[1.0, -0.5]];
        compressor.process(&mut impulse);
        assert_eq!(impulse, [[1.0, -0.5]]);

        let mut unfiltered = StereoCompressor::with_settings(
            rate,
            CompressorSettings {
                sidechain_hp_hz: 0.0,
                ..settings
            },
        )
        .unwrap();
        let mut dc = vec![[0.5, 0.0]; rate as usize / 10];
        compressor.process(&mut dc);
        unfiltered.process(&mut vec![[0.5, 0.0]; dc.len()]);
        assert!(compressor.gain_reduction_db() < 0.1);
        assert!(unfiltered.gain_reduction_db() > 8.0);

        let mut stepped = StereoCompressor::with_settings(rate, settings).unwrap();
        stepped.process(&mut vec![[0.7, 0.0]; 512]);
        compressor.reset();
        compressor.process(&mut vec![[0.7, 0.0]; 512]);
        stepped.process(&mut [[0.0; 2]; 256]);
        compressor.advance_silence(256);
        assert_eq!(stepped.gain_reduction_db(), compressor.gain_reduction_db());
    }
}
