//! Eight-line Householder feedback network adapted from Synth's Sky reverb.

use crate::{audio::StereoFrame, ramp::Ramp};

const DELAYS: [f64; 8] = [
    0.0297, 0.0371, 0.0411, 0.0437, 0.0531, 0.0617, 0.0719, 0.0797,
];

struct Tank {
    samples: Box<[f32]>,
    cursor: usize,
    filtered: f32,
    feedback: f32,
    delay: f32,
    phase_offset: [f32; 2],
}

struct Color {
    mode: u8,
    predelay: Vec<StereoFrame>,
    predelay_cursor: usize,
    phase: f32,
    phase_step: f32,
    depth: f32,
    previous: StereoFrame,
    shimmer: Option<Shimmer>,
}

struct Shimmer {
    line: Vec<f32>,
    cursor: usize,
    phase: f32,
    length: f32,
}

impl Shimmer {
    fn new(rate: f64) -> Self {
        let length = (rate * 0.06) as f32;
        Self {
            line: vec![0.0; length.ceil() as usize + 3],
            cursor: 0,
            phase: 0.0,
            length,
        }
    }

    fn tick(&mut self, previous: StereoFrame) -> f32 {
        self.line[self.cursor] = 0.5 * (previous[0] + previous[1]);
        self.cursor = (self.cursor + 1) % self.line.len();
        self.phase = (self.phase + self.length.recip()).fract();
        let second = (self.phase + 0.5).fract();
        let window = 0.5 - 0.5 * (std::f32::consts::TAU * self.phase).cos();
        let a = read(
            &self.line,
            self.cursor,
            1.0 + (1.0 - self.phase) * self.length,
        );
        let b = read(&self.line, self.cursor, 1.0 + (1.0 - second) * self.length);
        0.16 * (window * a + (1.0 - window) * b)
    }
}

fn read(samples: &[f32], cursor: usize, delay: f32) -> f32 {
    let whole = delay as usize;
    let index = if cursor >= whole {
        cursor - whole
    } else {
        cursor + samples.len() - whole
    };
    let older = if index == 0 {
        samples.len() - 1
    } else {
        index - 1
    };
    samples[index] + delay.fract() * (samples[older] - samples[index])
}

pub struct SkyReverb {
    tanks: [Tank; DELAYS.len()],
    damping: f32,
    color: Option<Color>,
    mix: Ramp,
    smoothing_frames: u32,
}

impl SkyReverb {
    pub fn new(rate: u32, mix: f64, decay_seconds: f64) -> Option<Self> {
        if !(44_100..=384_000).contains(&rate)
            || !(0.0..=1.0).contains(&mix)
            || !(0.1..=12.0).contains(&decay_seconds)
        {
            return None;
        }
        Some(Self::configured(rate, mix, decay_seconds, 4_000.0, None))
    }

    pub(super) fn from_graph(
        rate: u32,
        mode: u8,
        [decay, pre, tone, modulation, mix]: [f32; 5],
    ) -> Self {
        let rate_hz = f64::from(rate);
        let color = Color {
            mode,
            predelay: vec![[0.0; 2]; (rate_hz * 0.2 * f64::from(pre)).round() as usize],
            predelay_cursor: 0,
            phase: 0.0,
            phase_step: (0.17 / rate_hz) as f32,
            depth: (rate_hz * 0.0007) as f32 * modulation,
            previous: [0.0; 2],
            shimmer: (mode == 3).then(|| Shimmer::new(rate_hz)),
        };
        Self::configured(
            rate,
            mix.into(),
            0.4 * 60_f64.powf(decay.into()),
            500.0 + 14_000.0 * f64::from(tone).powi(2),
            Some(color),
        )
    }

    fn configured(
        rate: u32,
        mix: f64,
        decay_seconds: f64,
        cutoff: f64,
        color: Option<Color>,
    ) -> Self {
        let rate_hz = f64::from(rate);
        let scale = match color.as_ref().map(|color| color.mode) {
            Some(1) => 0.72,
            Some(2 | 3) => 1.8,
            _ => 1.2,
        };
        let mut i = 0;
        let tanks = DELAYS.map(|seconds| {
            let seconds = seconds * scale;
            let delay = (seconds * rate_hz).round() as f32;
            let length = delay as usize
                + color
                    .as_ref()
                    .map_or(0, |color| color.depth.ceil() as usize + 2);
            let (sin, cos) = (i as f32).sin_cos();
            i += 1;
            Tank {
                samples: vec![0.0; length].into_boxed_slice(),
                cursor: 0,
                filtered: 0.0,
                feedback: 0.001_f64.powf(seconds / decay_seconds) as f32,
                delay,
                phase_offset: [sin, cos],
            }
        });
        Self {
            tanks,
            damping: (1.0 - (-std::f64::consts::TAU * cutoff / rate_hz).exp()) as f32,
            color,
            mix: Ramp::new(mix),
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
        if let Some(color) = &mut self.color {
            color.predelay.fill([0.0; 2]);
            color.predelay_cursor = 0;
            color.phase = 0.0;
            color.previous = [0.0; 2];
            if let Some(shimmer) = &mut color.shimmer {
                shimmer.line.fill(0.0);
                shimmer.cursor = 0;
                shimmer.phase = 0.0;
            }
        }
        for tank in &mut self.tanks {
            tank.samples.fill(0.0);
            tank.cursor = 0;
            tank.filtered = 0.0;
        }
    }

    pub fn process(&mut self, frames: &mut [StereoFrame]) {
        for frame in frames {
            let mut injection = *frame;
            let mut shimmer = 0.0;
            let mut modulation = None;
            if let Some(color) = &mut self.color {
                if !color.predelay.is_empty() {
                    injection =
                        std::mem::replace(&mut color.predelay[color.predelay_cursor], *frame);
                    color.predelay_cursor += 1;
                    if color.predelay_cursor == color.predelay.len() {
                        color.predelay_cursor = 0;
                    }
                }
                if color.depth != 0.0 {
                    color.phase = (color.phase + color.phase_step).fract();
                    let (sin, cos) = (std::f32::consts::TAU * color.phase).sin_cos();
                    modulation = Some([sin * color.depth, cos * color.depth]);
                }
                if let Some(effect) = &mut color.shimmer {
                    shimmer = effect.tick(color.previous);
                }
            }
            let mut reads = [0.0; DELAYS.len()];
            let mut sum = 0.0;
            for (tank, output) in self.tanks.iter_mut().zip(&mut reads) {
                let distance = tank.delay
                    + modulation.map_or(0.0, |[sin, cos]| {
                        sin * tank.phase_offset[1] + cos * tank.phase_offset[0]
                    });
                let sample = if self.color.is_some() {
                    read(&tank.samples, tank.cursor, distance)
                } else {
                    tank.samples[tank.cursor]
                };
                tank.filtered += (sample - tank.filtered) * self.damping;
                *output = tank.filtered;
                sum += *output;
            }
            for (i, (tank, read)) in self.tanks.iter_mut().zip(reads).enumerate() {
                let reflected = read - sum * 0.25;
                let polarity = if i % 4 < 2 { 0.5 } else { -0.5 };
                let input = injection[i % 2] * polarity + reflected * tank.feedback + shimmer;
                // Bounded feedback with unity small-signal gain.
                tank.samples[tank.cursor] = input / (1.0 + input.abs());
                tank.cursor += 1;
                if tank.cursor == tank.samples.len() {
                    tank.cursor = 0;
                }
            }
            let [a, b, c, d, e, f, g, h] = reads;
            let mix = self.mix.tick() as f32;
            let mut wet = [(a + c - e + g) * 0.5, (b - d + f + h) * 0.5];
            if let Some(color) = &mut self.color {
                if color.mode == 2 {
                    wet = super::rack::blend(wet, color.previous, 0.5);
                }
                color.previous = wet;
            }
            for (dry, wet) in frame.iter_mut().zip(wet) {
                *dry += (wet - *dry) * mix;
            }
        }
    }
}
