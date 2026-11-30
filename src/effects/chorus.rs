//! Quadrature and cross-channel modulation adapted from Synth's Dimension effect.

use crate::{audio::StereoFrame, ramp::Ramp};

pub struct DimensionChorus {
    line: Vec<StereoFrame>,
    cursor: usize,
    phase: usize,
    phase_step: usize,
    lfo: &'static [f32; 1 << TABLE_BITS],
    base_frames: f64,
    width_frames: f64,
    mix: Ramp,
    cross: bool,
    feedback: f32,
    damping: f32,
    filtered: StereoFrame,
    smoothing_frames: u32,
}

const PHASE_BITS: u32 = 24;
const TABLE_BITS: u32 = 10;
const PHASE_LENGTH: usize = 1 << PHASE_BITS;
static LFO: std::sync::OnceLock<[f32; 1 << TABLE_BITS]> = std::sync::OnceLock::new();

impl DimensionChorus {
    pub fn new(rate: u32, mix: f64) -> Option<Self> {
        if !(44_100..=384_000).contains(&rate) || !(0.0..=1.0).contains(&mix) {
            return None;
        }
        Some(Self::configured(
            rate, mix, 0.35, 17.0, 4.2, 0.12, true, 1.0,
        ))
    }

    pub(super) fn from_graph(
        rate: u32,
        studio: bool,
        mode: u8,
        [speed, depth, manual, regen, mix]: [f32; 5],
    ) -> Self {
        let speed = f64::from(speed);
        let manual = f64::from(manual);
        let hz = if studio {
            0.05 * 100_f64.powf(speed)
        } else {
            0.03 * (5.0_f64 / 0.03).powf(speed)
        };
        let cross = mode == 0;
        let base = if cross {
            8.0 + manual * 18.0
        } else if studio {
            0.7 + manual * 9.0
        } else {
            0.3 + manual * 11.7
        };
        let width = if cross { 7.0 } else { (base * 0.9).min(5.0) } * f64::from(depth);
        let feedback = if cross {
            0.2
        } else if mode == 2 {
            -0.92
        } else {
            0.92
        } * regen;
        let damping = if studio {
            1.0 - (-std::f32::consts::TAU * (500.0 + manual as f32 * manual as f32 * 14_000.0)
                / rate as f32)
                .exp()
        } else {
            1.0
        };
        Self::configured(rate, mix.into(), hz, base, width, feedback, cross, damping)
    }

    fn configured(
        rate: u32,
        mix: f64,
        hz: f64,
        base: f64,
        width: f64,
        feedback: f32,
        cross: bool,
        damping: f32,
    ) -> Self {
        let rate_f64 = f64::from(rate);
        let base_frames = base * rate_f64 / 1_000.0;
        let width_frames = width * rate_f64 / 1_000.0;
        Self {
            line: vec![[0.0; 2]; (base_frames + width_frames).ceil() as usize + 2],
            cursor: 0,
            phase: 0,
            phase_step: (hz * PHASE_LENGTH as f64 / rate_f64).round() as usize,
            lfo: LFO.get_or_init(|| {
                std::array::from_fn(|i| {
                    (std::f32::consts::TAU * i as f32 / (1 << TABLE_BITS) as f32).sin()
                })
            }),
            base_frames,
            width_frames,
            mix: Ramp::new(mix),
            feedback,
            cross,
            damping,
            filtered: [0.0; 2],
            smoothing_frames: rate.div_ceil(100),
        }
    }

    pub fn set_mix(&mut self, mix: f64) -> bool {
        if !(0.0..=1.0).contains(&mix) {
            return false;
        }
        self.mix.set(mix, self.smoothing_frames);
        true
    }

    pub fn reset(&mut self) {
        self.line.fill([0.0; 2]);
        self.cursor = 0;
        self.phase = 0;
        self.filtered = [0.0; 2];
    }

    pub fn process(&mut self, frames: &mut [StereoFrame]) {
        for frame in frames {
            let a = self.lfo(self.phase);
            let b = self.lfo(self.phase + PHASE_LENGTH / 4);
            self.phase = (self.phase + self.phase_step) & (PHASE_LENGTH - 1);
            let left = self.read(self.base_frames + self.width_frames * a)[0];
            let right = self.read(self.base_frames + self.width_frames * b)[1];
            let mut wet = [left, right];
            if self.cross {
                let cross = self.read(self.base_frames - self.width_frames * b);
                wet = [(left + cross[1]) * 0.5, (right - cross[0]) * 0.5];
            }
            if self.damping != 1.0 {
                for (state, sample) in self.filtered.iter_mut().zip(&mut wet) {
                    *state += (*sample - *state) * self.damping;
                    *sample = *state;
                }
            }
            let mix = self.mix.tick() as f32;
            self.line[self.cursor] =
                std::array::from_fn(|ch| (frame[ch] + self.feedback * wet[ch]).tanh());
            self.cursor += 1;
            if self.cursor == self.line.len() {
                self.cursor = 0;
            }
            for (dry, wet) in frame.iter_mut().zip(wet) {
                *dry += (wet - *dry) * mix;
            }
        }
    }

    fn lfo(&self, phase: usize) -> f64 {
        const SHIFT: u32 = PHASE_BITS - TABLE_BITS;
        let index = (phase & (PHASE_LENGTH - 1)) >> SHIFT;
        let fraction = (phase & ((1 << SHIFT) - 1)) as f32 / (1 << SHIFT) as f32;
        let next = (index + 1) & ((1 << TABLE_BITS) - 1);
        f64::from(self.lfo[index] + fraction * (self.lfo[next] - self.lfo[index]))
    }

    fn read(&self, delay: f64) -> StereoFrame {
        let whole = delay as usize;
        let fraction = (delay - whole as f64) as f32;
        let len = self.line.len();
        let index = if self.cursor >= whole {
            self.cursor - whole
        } else {
            self.cursor + len - whole
        };
        let older = if index == 0 { len - 1 } else { index - 1 };
        let near = self.line[index];
        let far = self.line[older];
        std::array::from_fn(|ch| near[ch] + fraction * (far[ch] - near[ch]))
    }
}
