//! Platform-independent stereo mixing for normalized PCM streams.

use serde::{Deserialize, Serialize};

use crate::ramp::Ramp;

/// One stereo sample frame, ordered left then right.
pub type StereoFrame = [f32; 2];

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MixSettings {
    /// Linear balance from hard left (-1) to hard right (+1).
    pub pan: f32,
    /// Strip gain from -60 to +12 dB.
    pub gain_db: f32,
}

impl MixSettings {
    pub(crate) fn is_valid(self) -> bool {
        (-1.0..=1.0).contains(&self.pan) && (-60.0..=12.0).contains(&self.gain_db)
    }

    fn gains(self) -> Option<StereoFrame> {
        if !self.is_valid() {
            return None;
        }
        let gain = 10.0_f32.powf(self.gain_db / 20.0);
        Some([
            gain * (1.0 - self.pan.max(0.0)),
            gain * (1.0 + self.pan.min(0.0)),
        ])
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

    /// Adds a mono source to the corresponding destination frames.
    pub fn mix_mono(&mut self, source: &[f32], destination: &mut [StereoFrame]) {
        for (&sample, frame) in source.iter().zip(destination) {
            frame[0] += sample * self.left.tick();
            frame[1] += sample * self.right.tick();
        }
    }

    /// Adds a stereo source, applying the balance as independent channel gains.
    pub fn mix_stereo(&mut self, source: &[StereoFrame], destination: &mut [StereoFrame]) {
        for (&[left, right], frame) in source.iter().zip(destination) {
            frame[0] += left * self.left.tick();
            frame[1] += right * self.right.tick();
        }
    }
}
