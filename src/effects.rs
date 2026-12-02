//! Reusable stereo effects. Processing runs in place with fixed storage.

mod chorus;
mod echo;
mod looper;
mod rack;
mod reverb;
mod ring;
mod tap_fade;
pub use chorus::DimensionChorus;
pub use rack::{
    EffectEdit, EffectEditError, EffectGraph, EffectRack, EffectStatus, GraphControls,
    ImportOptions, ImportOutcome, ImportReport, MAX_EFFECT_IMPORT_BYTES,
};
pub use reverb::SkyReverb;

use serde::{Deserialize, Serialize};

use crate::audio::StereoFrame;
use crate::ramp::Ramp;

const MAX_DELAY_MS: f64 = 2_000.0;

/// Stereo-linked peak compressor. Both channels use the same smoothed gain.
pub struct StereoCompressor {
    threshold: f64,
    attack: f64,
    release: f64,
    gain: f64,
}

impl StereoCompressor {
    pub fn new(rate: u32, threshold_db: f64) -> Option<Self> {
        if !(1..=384_000).contains(&rate) || !(-60.0..=0.0).contains(&threshold_db) {
            return None;
        }
        let coefficient = |seconds: f64| (-1.0 / (seconds * f64::from(rate))).exp();
        Some(Self {
            threshold: 10f64.powf(threshold_db / 20.0),
            attack: coefficient(0.003),
            release: coefficient(0.080),
            gain: 1.0,
        })
    }

    pub fn process(&mut self, frames: &mut [StereoFrame]) {
        for frame in frames {
            let peak = f64::from(frame[0].abs().max(frame[1].abs()));
            let target = if peak > self.threshold {
                0.25 + 0.75 * self.threshold / peak
            } else {
                1.0
            };
            let coefficient = if target < self.gain {
                self.attack
            } else {
                self.release
            };
            self.gain = target + coefficient * (self.gain - target);
            frame[0] *= self.gain as f32;
            frame[1] *= self.gain as f32;
        }
    }

    pub fn reset(&mut self) {
        self.gain = 1.0;
    }

    pub fn advance_silence(&mut self, frames: usize) {
        if self.gain != 1.0 {
            self.gain = 1.0 + (self.gain - 1.0) * self.release.powf(frames as f64);
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DelaySettings {
    pub time_ms: f64,
    pub feedback: f64,
    pub mix: f64,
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

#[derive(Clone, Copy, PartialEq)]
struct Tap {
    frames: usize,
    fraction: f64,
}

impl Tap {
    fn new(sample_rate: u32, ms: f64) -> Self {
        let delay = (f64::from(sample_rate) * ms / 1_000.0).max(1.0);
        let frames = delay as usize;
        Self {
            frames,
            fraction: delay - frames as f64,
        }
    }
}

/// A stereo delay with cross-channel feedback and a movable read tap.
/// Its maximum delay buffer is allocated at construction.
pub struct StereoDelay {
    line: Vec<StereoFrame>,
    cursor: usize,
    written: usize,
    nonzero_frames: usize,
    sample_rate: u32,
    tap: Tap,
    next_tap: Tap,
    requested_tap: Tap,
    blend: Ramp,
    feedback: Ramp,
    mix: Ramp,
    smoothing_frames: u32,
}

impl StereoDelay {
    pub fn buffer_bytes(&self) -> usize {
        self.line.capacity() * size_of::<StereoFrame>()
    }

    /// Supports sample rates through 384 kHz and delay times of 1–2000 ms.
    pub fn new(sample_rate: u32, settings: DelaySettings) -> Option<Self> {
        if !(1..=384_000).contains(&sample_rate) || !settings.is_valid() {
            return None;
        }
        let tap = Tap::new(sample_rate, settings.time_ms);
        Some(Self {
            line: vec![[0.0; 2]; Tap::new(sample_rate, MAX_DELAY_MS).frames],
            cursor: 0,
            written: 0,
            nonzero_frames: 0,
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
    pub fn set_time(&mut self, time_ms: f64) -> bool {
        if !(1.0..=MAX_DELAY_MS).contains(&time_ms) {
            return false;
        }
        self.requested_tap = Tap::new(self.sample_rate, time_ms);
        if self.written == 0 {
            self.tap = self.requested_tap;
            self.next_tap = self.tap;
            self.blend = Ramp::new(0.0);
        }
        true
    }

    /// Adjusts feedback and wet mix over 10 ms. Zero mix bypasses the delay.
    pub fn set_controls(&mut self, feedback: f64, mix: f64) -> bool {
        if !(0.0..=0.95).contains(&feedback) || !(0.0..=1.0).contains(&mix) {
            return false;
        }
        self.feedback.set(feedback, self.smoothing_frames);
        self.mix.set(mix, self.smoothing_frames);
        true
    }

    pub fn has_tail(&self) -> bool {
        self.nonzero_frames != 0
    }

    pub fn is_bypassed(&self) -> bool {
        self.mix.value == 0.0 && self.mix.target == 0.0 && !self.has_tail()
    }

    pub fn advance_silence(&mut self, frames: usize) {
        debug_assert!(!self.has_tail());
        self.mix.advance(frames);
        self.feedback.advance(frames);
        self.clear();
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
            let left = f64::from(left);
            let right = f64::from(right);
            if self.written == self.line.len() && self.line[self.cursor] != [0.0; 2] {
                self.nonzero_frames -= 1;
            }
            let next = [
                (left + feedback * delayed[1]) as f32,
                (right + feedback * delayed[0]) as f32,
            ]
            .map(|sample| if sample.abs() < 1.0e-20 { 0.0 } else { sample });
            self.nonzero_frames += usize::from(next != [0.0; 2]);
            self.line[self.cursor] = next;
            self.written = (self.written + 1).min(self.line.len());
            self.cursor += 1;
            if self.cursor == self.line.len() {
                self.cursor = 0;
            }
            *frame = [
                (left * (1.0 - wet) + delayed[0] * wet) as f32,
                (right * (1.0 - wet) + delayed[1] * wet) as f32,
            ];
        }
    }

    /// Invalidates the history in constant time, including on PCM reconnect.
    pub fn clear(&mut self) {
        self.cursor = 0;
        self.written = 0;
        self.nonzero_frames = 0;
        self.tap = self.requested_tap;
        self.next_tap = self.tap;
        self.blend = Ramp::new(0.0);
    }

    fn read_tap(&self, tap: Tap) -> [f64; 2] {
        let mut current = self.history(tap.frames).map(f64::from);
        if tap.fraction != 0.0 {
            let older = self.history(tap.frames + 1).map(f64::from);
            current[0] += (older[0] - current[0]) * tap.fraction;
            current[1] += (older[1] - current[1]) * tap.fraction;
        }
        current
    }

    fn history(&self, frames: usize) -> StereoFrame {
        if frames > self.written {
            return [0.0; 2];
        }
        let index = if self.cursor >= frames {
            self.cursor - frames
        } else {
            self.line.len() - (frames - self.cursor)
        };
        self.line[index]
    }
}

/// Applies the same gain to both channels to preserve their stereo balance.
/// Peaks at or below 0.95 pass through; larger peaks approach 0.99.
pub fn limit_peaks(frames: &mut [StereoFrame]) {
    for frame in frames {
        let peak = frame[0].abs().max(frame[1].abs());
        if peak > 0.95 {
            let gain = limiting_gain(f64::from(peak)) as f32;
            frame[0] *= gain;
            frame[1] *= gain;
        }
    }
}

pub fn limit_peaks_f64(frames: &mut [[f64; 2]]) {
    for frame in frames {
        let peak = frame[0].abs().max(frame[1].abs());
        if peak > 0.95 {
            let gain = limiting_gain(peak);
            frame[0] *= gain;
            frame[1] *= gain;
        }
    }
}

fn limiting_gain(peak: f64) -> f64 {
    let excess = peak - 0.95;
    (0.95 + 0.04 * (excess / (0.04 + excess))) / peak
}
