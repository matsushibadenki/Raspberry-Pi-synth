//! Platform-independent stereo mixing for normalized PCM streams.

use serde::{Deserialize, Serialize};

use crate::ramp::Ramp;

/// One stereo sample frame, ordered left then right.
pub type StereoFrame = [f32; 2];

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MixSettings {
    /// Linear balance from hard left (-1) to hard right (+1).
    pub pan: f64,
    /// Strip gain from -60 to +12 dB.
    pub gain_db: f64,
}

impl MixSettings {
    pub(crate) fn is_valid(self) -> bool {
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

    pub fn apply(&mut self, gain_db: f64, samples: &mut [StereoFrame]) {
        if gain_db != self.target_db && (-60.0..=24.0).contains(&gain_db) {
            self.target_db = gain_db;
            self.level.set(10.0_f64.powf(gain_db / 20.0), self.frames);
        }
        for [left, right] in samples {
            let gain = self.level.tick() as f32;
            *left *= gain;
            *right *= gain;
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
