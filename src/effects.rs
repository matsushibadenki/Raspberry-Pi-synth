//! Reusable stereo effects. Processing runs in place with fixed storage.

use serde::{Deserialize, Serialize};

use crate::audio::StereoFrame;
use crate::ramp::Ramp;

const MAX_DELAY_MS: f32 = 2_000.0;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DelaySettings {
    pub time_ms: f32,
    pub feedback: f32,
    pub mix: f32,
}

impl Default for DelaySettings {
    fn default() -> Self {
        Self {
            time_ms: 250.0,
            feedback: 0.35,
            mix: 0.25,
        }
    }
}

impl DelaySettings {
    pub(crate) fn is_valid(self) -> bool {
        (1.0..=MAX_DELAY_MS).contains(&self.time_ms)
            && (0.0..=0.95).contains(&self.feedback)
            && (0.0..=1.0).contains(&self.mix)
    }
}

/// A stereo delay with cross-channel feedback and a movable read tap.
/// Its maximum delay buffer is allocated at construction.
pub struct StereoDelay {
    line: Vec<StereoFrame>,
    cursor: usize,
    written: usize,
    sample_rate: u32,
    tap: usize,
    next_tap: usize,
    requested_tap: usize,
    blend: Ramp,
    feedback: Ramp,
    mix: Ramp,
    smoothing_frames: u32,
}

impl StereoDelay {
    /// Supports sample rates through 384 kHz and delay times of 1–2000 ms.
    pub fn new(sample_rate: u32, settings: DelaySettings) -> Option<Self> {
        if !(1..=384_000).contains(&sample_rate) || !settings.is_valid() {
            return None;
        }
        let tap = Self::frames(sample_rate, settings.time_ms);
        Some(Self {
            line: vec![[0.0; 2]; Self::frames(sample_rate, MAX_DELAY_MS)],
            cursor: 0,
            written: 0,
            sample_rate,
            tap,
            next_tap: tap,
            requested_tap: tap,
            blend: Ramp::new(0.0),
            feedback: Ramp::new(settings.feedback),
            mix: Ramp::new(settings.mix),
            smoothing_frames: sample_rate.div_ceil(100),
        })
    }

    /// Requests a new delay time. Active taps crossfade over 10 ms.
    /// During a crossfade, only the latest subsequent target is retained.
    pub fn set_time(&mut self, time_ms: f32) -> bool {
        if !(1.0..=MAX_DELAY_MS).contains(&time_ms) {
            return false;
        }
        self.requested_tap = Self::frames(self.sample_rate, time_ms);
        if self.written == 0 {
            self.tap = self.requested_tap;
            self.next_tap = self.tap;
            self.blend = Ramp::new(0.0);
        }
        true
    }

    /// Adjusts feedback and wet mix over 10 ms. Zero mix bypasses the delay.
    pub fn set_controls(&mut self, feedback: f32, mix: f32) -> bool {
        if !(0.0..=0.95).contains(&feedback) || !(0.0..=1.0).contains(&mix) {
            return false;
        }
        self.feedback.set(feedback, self.smoothing_frames);
        self.mix.set(mix, self.smoothing_frames);
        true
    }

    pub fn process(&mut self, frames: &mut [StereoFrame]) {
        for frame in frames {
            let wet = self.mix.tick();
            if wet == 0.0 && self.mix.target == 0.0 {
                self.clear();
                return;
            }
            let [left, right] = *frame;
            if self.tap == self.next_tap && self.tap != self.requested_tap {
                self.next_tap = self.requested_tap;
                self.blend.set(1.0, self.smoothing_frames);
            }
            let mut delayed = self.read_tap(self.tap);
            if self.tap != self.next_tap {
                let next = self.read_tap(self.next_tap);
                let blend = self.blend.tick();
                delayed[0] += (next[0] - delayed[0]) * blend;
                delayed[1] += (next[1] - delayed[1]) * blend;
                if blend == 1.0 {
                    self.tap = self.next_tap;
                    self.blend = Ramp::new(0.0);
                }
            }
            let feedback = self.feedback.tick();
            self.line[self.cursor] = [left + feedback * delayed[1], right + feedback * delayed[0]];
            self.written = (self.written + 1).min(self.line.len());
            self.cursor += 1;
            if self.cursor == self.line.len() {
                self.cursor = 0;
            }
            *frame = [
                left * (1.0 - wet) + delayed[0] * wet,
                right * (1.0 - wet) + delayed[1] * wet,
            ];
        }
    }

    /// Invalidates the history in constant time, including on PCM reconnect.
    pub fn clear(&mut self) {
        self.cursor = 0;
        self.written = 0;
        self.tap = self.requested_tap;
        self.next_tap = self.tap;
        self.blend = Ramp::new(0.0);
    }

    fn read_tap(&self, tap: usize) -> StereoFrame {
        if tap > self.written {
            return [0.0; 2];
        }
        let index = if self.cursor >= tap {
            self.cursor - tap
        } else {
            self.line.len() - (tap - self.cursor)
        };
        self.line[index]
    }

    fn frames(sample_rate: u32, ms: f32) -> usize {
        (f64::from(sample_rate) * f64::from(ms) / 1_000.0)
            .round()
            .max(1.0) as usize
    }
}

/// Applies the same gain to both channels to preserve their stereo balance.
/// Peaks at or below 0.95 pass through; larger peaks approach 0.99.
pub fn limit_peaks(frames: &mut [StereoFrame]) {
    const KNEE: f32 = 0.95;
    const SPAN: f32 = 0.04;
    for frame in frames {
        let peak = frame[0].abs().max(frame[1].abs());
        if peak > KNEE {
            let excess = peak - KNEE;
            let limited = KNEE + SPAN * (excess / (SPAN + excess));
            let gain = limited / peak;
            frame[0] *= gain;
            frame[1] *= gain;
        }
    }
}
