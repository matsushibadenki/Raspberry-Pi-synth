mod spectrum;
mod voice;

use crate::ramp::Ramp;

use spectrum::UnitCircle;
use voice::{SpectralField, Voice};

const PARAMETER_COUNT: usize = 10;
const DEFAULTS: [f32; PARAMETER_COUNT] =
    [0.50, 0.18, 0.65, 0.78, 0.50, 0.35, 0.50, 0.38, 0.50, 0.50];

pub struct SpectralDSP {
    sample_rate: f64,
    voices: [Voice; 128],
    active: [usize; 128],
    count: usize,
    circle: UnitCircle,
    controls: [f32; PARAMETER_COUNT],
    targets: [f32; PARAMETER_COUNT],
    pedal: f32,
    tick: usize,
    control_frames: usize,
    pitch: Ramp,
}

impl SpectralDSP {
    pub(super) fn new(sample_rate: f64) -> Self {
        let sample_rate = if sample_rate.is_finite() && (8_000.0..=384_000.0).contains(&sample_rate)
        {
            sample_rate
        } else {
            48_000.0
        };
        Self {
            sample_rate,
            voices: [Voice::default(); 128],
            active: [0; 128],
            count: 0,
            circle: UnitCircle::new(),
            controls: DEFAULTS,
            targets: DEFAULTS,
            pedal: 0.0,
            tick: 0,
            control_frames: (sample_rate / 1_500.0).round() as usize,
            pitch: Ramp::new(1.0),
        }
    }

    pub(super) fn note_on(&mut self, note: usize, velocity: f32, soft: bool) {
        if note >= self.voices.len() || !velocity.is_finite() {
            return;
        }
        if velocity <= 0.0 {
            self.voices[note].held = false;
            return;
        }
        let frequency = 440.0 * 2.0_f64.powf((note as f64 - 69.0) / 12.0);
        let voice = &mut self.voices[note];
        if voice.partial_count == 0 {
            *voice = Voice::new(frequency / self.sample_rate);
            if voice.partial_count == 0 {
                return;
            }
            self.active[self.count] = note;
            self.count += 1;
        }
        voice.gate_on(velocity, soft);
    }

    pub(super) fn active_voice_count(&self) -> usize {
        self.count
    }

    pub(super) fn note_off(&mut self, note: usize) {
        self.voices[note].held = false;
    }

    pub(super) fn sustain(&mut self, amount: f32) {
        self.pedal = amount;
    }

    pub(super) fn set_motion(&mut self, motion: f32) {
        self.targets[5] = motion;
    }

    pub(super) fn set_tilt(&mut self, tilt: f32) {
        self.targets[3] = tilt;
    }

    pub(super) fn set_pitch_ratio(&mut self, ratio: f64) {
        self.pitch
            .set(ratio, (self.sample_rate * 0.005).ceil() as u32);
    }

    pub(super) fn reset(&mut self) {
        self.voices.fill(Voice::default());
        self.count = 0;
        self.pedal = 0.0;
        self.pitch = Ramp::new(1.0);
    }

    pub(super) fn render(&mut self, frames: &mut [[f32; 2]]) {
        let dt = self.control_frames as f32 / self.sample_rate as f32;
        let smooth = 1.0 - (-dt / 0.024).exp();
        let mut release = 0.0;
        // Derive from the current smoothed value so buffer boundaries do not change the envelope.
        let release_step = |amount: f32| {
            let seconds = 0.035 + amount * amount * 1.25 + self.pedal * self.pedal * 2.0;
            1.0 - (-1.0 / (self.sample_rate as f32 * seconds)).exp()
        };
        for frame in frames {
            if self.tick == 0 {
                for (value, target) in self.controls.iter_mut().zip(self.targets) {
                    *value += (target - *value) * smooth;
                }
                release = release_step(self.controls[4]);
                if self.count != 0 {
                    let field = SpectralField::new(&self.controls, self.sample_rate as f32);
                    for &note in &self.active[..self.count] {
                        self.voices[note].update(&field, dt, self.control_frames);
                    }
                }
            } else if release == 0.0 {
                release = release_step(self.controls[4]);
            }
            self.tick = (self.tick + 1) % self.control_frames;
            let pitch = self.pitch.tick();
            let balance = self.controls[0] * 2.0 - 1.0;
            let mut mixed = 0.0;
            let mut slot = 0;
            while slot < self.count {
                let note = self.active[slot];
                let voice = &mut self.voices[note];
                if let Some(sample) =
                    voice.sample(&self.circle, release, self.pedal, balance, pitch)
                {
                    mixed += sample;
                    slot += 1;
                } else {
                    *voice = Voice::default();
                    self.count -= 1;
                    self.active[slot] = self.active[self.count];
                }
            }
            let gain = 0.22 * (2.0 * self.controls[8]).powi(2);
            let sample = gain * mixed;
            let limited = sample / (1.0 + sample.abs());
            *frame = [limited; 2];
        }
    }
}
