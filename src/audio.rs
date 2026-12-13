//! Platform-independent stereo mixing for normalized PCM streams.

use serde::{Deserialize, Serialize};

use crate::ramp::Ramp;

pub mod filter_bank;
pub mod resample;

pub(crate) fn one_pole_coefficient(rate: f64, ms: f64) -> f64 {
    -(-1_000.0 / (ms * rate)).exp_m1()
}

/// One stereo sample frame, ordered left then right.
pub type StereoFrame = [f32; 2];
/// Normalized stereo accumulator for full-resolution signed 32-bit PCM.
pub type StereoFrame64 = [f64; 2];

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MixSettings {
    /// Linear balance from hard left (-1) to hard right (+1).
    pub pan: f64,
    /// Strip gain from -60 to +12 dB.
    pub gain_db: f64,
}

impl MixSettings {
    pub fn is_valid(self) -> bool {
        (-1.0..=1.0).contains(&self.pan) && (-60.0..=12.0).contains(&self.gain_db)
    }

    fn gains(self) -> Option<[f64; 2]> {
        if !self.is_valid() {
            return None;
        }
        let gain = 10.0_f64.powf(self.gain_db / 20.0);
        Some([
            gain * (1.0 - self.pan.max(0.0)),
            gain * (1.0 + self.pan.min(0.0)),
        ])
    }
}

/// A smoothed instrument gain for stereo sources.
pub struct LinearGain {
    level: Ramp,
    target_db: f64,
    frames: u32,
}

impl LinearGain {
    pub fn new(rate: u32) -> Self {
        Self {
            level: Ramp::new(1.0),
            target_db: 0.0,
            frames: rate.div_ceil(100).max(1),
        }
    }

    fn set_gain(&mut self, gain_db: f64) {
        if gain_db != self.target_db && (-60.0..=24.0).contains(&gain_db) {
            self.target_db = gain_db;
            self.level.set(10.0_f64.powf(gain_db / 20.0), self.frames);
        }
    }

    pub fn apply_f64(&mut self, gain_db: f64, samples: &mut [StereoFrame64]) {
        self.set_gain(gain_db);
        for [left, right] in samples {
            let gain = self.level.tick();
            *left *= gain;
            *right *= gain;
        }
    }

    pub fn apply(&mut self, gain_db: f64, samples: &mut [StereoFrame]) {
        self.set_gain(gain_db);
        for [left, right] in samples {
            let gain = self.level.tick() as f32;
            *left *= gain;
            *right *= gain;
        }
    }
}

/// Smoothed post-effects stereo gain, balance and mute for one route.
pub struct MixGate {
    left: Ramp,
    right: Ramp,
    settings: MixSettings,
    muted: bool,
    fade_frames: u32,
}

impl MixGate {
    pub fn new(rate: u32) -> Self {
        Self::with_muted(rate, false)
    }

    pub fn with_muted(rate: u32, muted: bool) -> Self {
        let gain = if muted { 0.0 } else { 1.0 };
        Self {
            left: Ramp::new(gain),
            right: Ramp::new(gain),
            settings: MixSettings::default(),
            muted,
            fade_frames: rate.div_ceil(100).max(1),
        }
    }

    /// Restores both channel levels before the first frame.
    pub fn with_settings(rate: u32, settings: MixSettings, muted: bool) -> Option<Self> {
        let gains = settings.gains()?;
        let [left, right] = if muted { [0.0; 2] } else { gains };
        Some(Self {
            left: Ramp::new(left),
            right: Ramp::new(right),
            settings,
            ..Self::with_muted(rate, muted)
        })
    }

    pub fn is_muted(&self) -> bool {
        self.muted
    }

    pub fn settings(&self) -> MixSettings {
        self.settings
    }

    pub fn set_muted(&mut self, muted: bool) {
        self.set(self.settings, muted);
    }

    pub fn set(&mut self, settings: MixSettings, muted: bool) -> bool {
        let Some(gains) = settings.gains() else {
            return false;
        };
        self.settings = settings;
        self.muted = muted;
        let [left, right] = if muted { [0.0; 2] } else { gains };
        self.left.set(left, self.fade_frames);
        self.right.set(right, self.fade_frames);
        true
    }

    pub fn advance_silence(&mut self, frames: usize) {
        self.left.advance(frames);
        self.right.advance(frames);
    }

    /// Adds a rendered route to the shared stereo output in one pass.
    pub fn mix_into_f64<T: Copy + Into<f64>>(
        &mut self,
        source: &[[T; 2]],
        mix: &mut [StereoFrame64],
    ) {
        if self.left.value == self.left.target && self.right.value == self.right.target {
            let [l, r] = [self.left.target, self.right.target];
            if l == 0.0 && r == 0.0 {
                return;
            }
            for (mixed, rendered) in mix.iter_mut().zip(source) {
                mixed[0] += rendered[0].into() * l;
                mixed[1] += rendered[1].into() * r;
            }
        } else {
            for (mixed, rendered) in mix.iter_mut().zip(source) {
                mixed[0] += rendered[0].into() * self.left.tick();
                mixed[1] += rendered[1].into() * self.right.tick();
            }
        }
    }

    pub fn mix_into(&mut self, source: &[StereoFrame], mix: &mut [StereoFrame]) {
        if self.left.value == self.left.target && self.right.value == self.right.target {
            let gains = [self.left.target as f32, self.right.target as f32];
            if gains == [0.0; 2] {
                return;
            }
            if gains == [1.0; 2] {
                for (mixed, rendered) in mix.iter_mut().zip(source) {
                    mixed[0] += rendered[0];
                    mixed[1] += rendered[1];
                }
            } else {
                for (mixed, rendered) in mix.iter_mut().zip(source) {
                    mixed[0] += rendered[0] * gains[0];
                    mixed[1] += rendered[1] * gains[1];
                }
            }
            return;
        }
        for (mixed, rendered) in mix.iter_mut().zip(source) {
            mixed[0] += rendered[0] * self.left.tick() as f32;
            mixed[1] += rendered[1] * self.right.tick() as f32;
        }
    }
}

/// One source's gain and pan. Sum multiple strips into the same stereo buffer.
pub struct MixStrip {
    left: Ramp,
    right: Ramp,
    smoothing_frames: u32,
}

impl MixStrip {
    pub fn new(sample_rate: u32, settings: MixSettings) -> Option<Self> {
        if sample_rate == 0 {
            return None;
        }
        let [left, right] = settings.gains()?;
        Some(Self {
            left: Ramp::new(left),
            right: Ramp::new(right),
            smoothing_frames: sample_rate.div_ceil(100),
        })
    }

    /// Applies valid gain and pan targets over the next 10 ms.
    pub fn set(&mut self, settings: MixSettings) -> bool {
        let Some([left, right]) = settings.gains() else {
            return false;
        };
        self.left.set(left, self.smoothing_frames);
        self.right.set(right, self.smoothing_frames);
        true
    }

    pub fn advance_silence(&mut self, frames: usize) {
        self.left.advance(frames);
        self.right.advance(frames);
    }

    /// Adds a mono source to the corresponding destination frames.
    pub fn mix_mono(&mut self, source: &[f32], destination: &mut [StereoFrame]) {
        for (&sample, frame) in source.iter().zip(destination) {
            frame[0] = (f64::from(frame[0]) + f64::from(sample) * self.left.tick()) as f32;
            frame[1] = (f64::from(frame[1]) + f64::from(sample) * self.right.tick()) as f32;
        }
    }

    /// Applies stereo balance and gain in place.
    pub fn apply_stereo_f64(&mut self, frames: &mut [StereoFrame64]) {
        for frame in frames {
            frame[0] *= self.left.tick();
            frame[1] *= self.right.tick();
        }
    }

    pub fn apply_stereo(&mut self, frames: &mut [StereoFrame]) {
        for frame in frames {
            frame[0] = (f64::from(frame[0]) * self.left.tick()) as f32;
            frame[1] = (f64::from(frame[1]) * self.right.tick()) as f32;
        }
    }

    /// Adds a stereo source, applying the balance as independent channel gains.
    pub fn mix_stereo(&mut self, source: &[StereoFrame], destination: &mut [StereoFrame]) {
        for (&[left, right], frame) in source.iter().zip(destination) {
            frame[0] = (f64::from(frame[0]) + f64::from(left) * self.left.tick()) as f32;
            frame[1] = (f64::from(frame[1]) + f64::from(right) * self.right.tick()) as f32;
        }
    }
}
