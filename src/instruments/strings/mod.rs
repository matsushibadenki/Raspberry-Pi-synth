//! A sample-free string section with independent tuning and vibrato per desk.
use std::f32::consts::TAU;

use super::ModelRevision;
use crate::{midi::ControlValue, ramp::Ramp};

mod body;
mod profile;
use profile::Profile;
pub use profile::StringModel;
mod room;
mod waveguide;
use body::BodyResonance;
use room::Room;
use waveguide::{BowJunction, Waveguide};

const VOICES: usize = 32;
const PARTIALS: usize = 12;
const BOW_POSITIONS: usize = 33;
const DETUNE: [f32; 3] = [0.9968, 1.0, 1.0036];
const PAN: [[f32; 2]; 3] = [[0.82, 0.29], [0.60, 0.60], [0.29, 0.82]];
const VIBRATO_HZ: [f32; 3] = [4.7, 5.3, 5.9];
const VIBRATO_DEPTH: [f32; 3] = [0.0027, 0.0038, 0.0031];
const BOW_ENTRY_SECONDS: [f32; 3] = [0.004, 0.0, 0.009];

// Normalized controls in AU address order from Expression through Bow Speed (5–15).
const PERFORMANCE_DEFAULTS: [f32; 11] = [1.0, 1.0, 0.5, 0.5, 0.5, 1.0, 1.0, 1.0, 0.5, 0.5, 0.5];

struct BowPerformance {
    vibrato: f32,
    bite: f32,
    pressure: f32,
    spread: f32,
    travel: f32,
    tuning_ratio: f32,
}

#[derive(Clone, Copy, PartialEq)]
enum Gate {
    Held,
    Pedal,
    Released,
}

#[derive(Clone, Copy, PartialEq)]
enum Articulation {
    Bowed,
    Pizzicato,
    Spiccato,
}

#[derive(Clone, Copy)]
struct Voice {
    note: u32,
    gate: Gate,
    articulation: Articulation,
    level: f32,
    peak: f32,
    frequency: f32,
    target_frequency: f32,
    glide_step: f32,
    glide_frames: u32,
    phase: [f32; 3],
    vibrato: [f32; 3],
    variation: f32,
    bridge_hz: f32,
    excitation: [f32; PARTIALS],
    weights: [f32; PARTIALS],
    partials: usize,
    last_partial_gain: f32,
    attack: f32,
    natural_decay: f32,
    contact_time: f32,
    impact: f32,
    age: f32,
    friction_low: f32,
    friction_high: f32,
}

impl Voice {
    const SILENT: Self = Self {
        note: 0,
        gate: Gate::Released,
        articulation: Articulation::Bowed,
        level: 0.0,
        peak: 0.0,
        frequency: 0.0,
        target_frequency: 0.0,
        glide_step: 0.0,
        glide_frames: 0,
        phase: [0.0; 3],
        vibrato: [0.0; 3],
        variation: 0.0,
        bridge_hz: 2550.0,
        excitation: [0.0; PARTIALS],
        weights: [0.0; PARTIALS],
        partials: 0,
        last_partial_gain: 0.0,
        attack: 0.0,
        natural_decay: 0.0,
        contact_time: 0.0,
        impact: 0.0,
        age: 0.0,
        friction_low: 0.0,
        friction_high: 0.0,
    };

    fn new(
        note: u32,
        velocity: f32,
        articulation: Articulation,
        rate: f32,
        variation: f32,
        profile: &Profile,
    ) -> Self {
        let frequency = note_frequency(note);
        let (peak, attack, natural_decay, contact_time) = match articulation {
            Articulation::Bowed => (
                0.145,
                (0.085 - 0.061 * velocity) * (1.0 + 0.14 * variation),
                0.0,
                0.0,
            ),
            Articulation::Pizzicato => (0.19, 0.003, 0.38 - 0.20 * note as f32 / 127.0, 0.009),
            Articulation::Spiccato => (
                0.10 + 0.095 * velocity,
                0.0055 - 0.0032 * velocity,
                0.012 + 0.014 * velocity,
                (0.015 + 0.026 * velocity) * (1.0 + 0.055 * variation),
            ),
        };
        let mut voice = Self {
            note,
            articulation,
            gate: Gate::Held,
            peak: (0.19 + 0.81 * velocity.sqrt()) * peak,
            frequency,
            target_frequency: frequency,
            phase: [0.0, 0.21, 0.47],
            vibrato: [
                0.16 + 0.13 * variation,
                0.39 - 0.17 * variation,
                0.75 + 0.18 * variation,
            ],
            variation,
            bridge_hz: profile.bridge_hz,
            attack: smoothing(rate, attack * profile.attack_scale),
            natural_decay: if natural_decay > 0.0 {
                smoothing(rate, natural_decay * profile.pluck_decay_scale)
            } else {
                0.0
            },
            contact_time,
            impact: 0.28 + 0.82 * velocity,
            ..Self::SILENT
        };
        for (index, excitation) in voice.excitation.iter_mut().enumerate() {
            let harmonic = (index + 1) as f32;
            *excitation = if articulation == Articulation::Pizzicato {
                let position = profile.pluck_position + 0.023 * variation;
                let falloff = if profile.body.is_some() {
                    harmonic * harmonic
                } else {
                    harmonic.powf(1.15)
                };
                (harmonic * position * std::f32::consts::PI).sin() / falloff
            } else {
                let phase = if index % 2 == 0 { 1.0 } else { -1.0 };
                phase * (0.83 + 0.17 * velocity).powf(harmonic - 1.0) / harmonic.powf(0.84)
            };
        }
        voice.update_harmonics(rate);
        voice
    }

    fn update_harmonics(&mut self, rate: f32) {
        self.partials = partial_count(self.frequency, rate);
        for index in 0..self.partials {
            let hz = self.frequency * (index + 1) as f32;
            let bridge = 1.0
                + 0.32
                    / (1.0 + ((hz - self.bridge_hz) / (self.bridge_hz * (900.0 / 2550.0))).powi(2));
            self.weights[index] = self.excitation[index] * bridge;
        }
        // Fade the final partial before it crosses the cutoff during a glide.
        let highest = self.frequency * self.partials as f32 / rate;
        let fade = ((0.46 - highest) / 0.03).clamp(0.0, 1.0);
        self.last_partial_gain = fade * fade * (3.0 - 2.0 * fade);
    }

    fn retune(&mut self, note: u32, rate: f32, transition: f32) {
        self.note = note;
        self.target_frequency = note_frequency(note);
        self.glide_frames = (rate * (0.004 + 0.048 * transition * transition)).round() as u32;
        self.glide_step = (self.target_frequency - self.frequency) / self.glide_frames as f32;
    }

    fn advance_glide(&mut self) -> bool {
        if self.glide_frames == 0 {
            return false;
        }
        self.glide_frames -= 1;
        self.frequency = if self.glide_frames == 0 {
            self.target_frequency
        } else {
            self.frequency + self.glide_step
        };
        true
    }

    fn sample_waveguide(
        &mut self,
        guide: &mut Waveguide,
        rate: f32,
        fast_release: f32,
        brightness: f32,
        speed: f32,
        contact: f32,
        performance: &BowPerformance,
    ) -> [f32; 2] {
        let inverse_rate = rate.recip();
        // Retune the delay taps in the existing waveguide. The reflected
        // waves and bow junction keep their state throughout the glide.
        self.advance_glide();
        self.age += inverse_rate;
        let driving = self.gate != Gate::Released;
        if driving {
            self.level += (self.peak - self.level) * self.attack;
        } else {
            self.level *= fast_release;
        }
        let vibrato = (self.vibrato[1] * TAU).sin();
        self.vibrato[1] += VIBRATO_HZ[1] * inverse_rate;
        self.vibrato[1] -= self.vibrato[1].trunc();
        let vibrato_entry = ((self.age - 0.065) * 3.3).clamp(0.0, 1.0);
        let modulation = 1.0 + vibrato * vibrato_entry * VIBRATO_DEPTH[1] * performance.vibrato;
        let frequency = self.frequency * performance.tuning_ratio * modulation;
        let acceleration = 1.0 + (self.age * 75.0).min(1.0) * (1.0 + performance.bite) * 3.0;
        let bow_velocity = if driving {
            (0.72 * speed)
                * (1.0 - acceleration.recip())
                * (0.85 + 0.30 * self.impact)
                * (1.08 - 0.16 * performance.travel)
        } else {
            0.0
        };
        let pressure = if driving {
            (performance.pressure * (1.16 - 0.32 * performance.travel)).min(1.0)
        } else {
            0.0
        };
        let signal = guide.sample(
            rate / frequency,
            contact,
            bow_velocity,
            pressure,
            brightness,
            inverse_rate,
        );
        let out = signal * self.level * 1.10;
        // Keep each register in a stable stereo position while the note glides.
        let pitch_position = (self.frequency - 330.0) / (self.frequency + 330.0);
        let pan = pitch_position * 0.36 * performance.spread;
        [out * (1.0 - pan), out * (1.0 + pan)]
    }

    fn active(&self) -> bool {
        self.gate == Gate::Held || self.gate == Gate::Pedal || self.level > 0.000015
    }

    fn sample(
        &mut self,
        inverse_rate: f32,
        brightness: f32,
        fast_release: f32,
        noise: f32,
        bow: &[f32; PARTIALS],
        performance: &BowPerformance,
    ) -> [f32; 2] {
        self.age += inverse_rate;
        let pizzicato = self.articulation == Articulation::Pizzicato;
        let spiccato = self.articulation == Articulation::Spiccato;
        if self.advance_glide() {
            self.update_harmonics(inverse_rate.recip());
        }
        if self.gate == Gate::Released {
            self.level *= fast_release;
        } else if self.articulation != Articulation::Bowed {
            if self.age < self.contact_time {
                let progress = self.age / self.contact_time;
                let pressure = if spiccato {
                    1.0 - 0.73 * progress * progress
                } else {
                    1.0
                };
                self.level += (self.peak * pressure - self.level) * self.attack;
            } else {
                self.level *= 1.0 - self.natural_decay;
                if self.level <= 0.000015 {
                    self.gate = Gate::Released;
                }
            }
        } else {
            self.level += (self.peak - self.level) * self.attack;
        }

        let onset = (1.0 - self.age * 22.0).max(0.0);
        let tilt = if pizzicato {
            0.65 + 0.30 * brightness + 0.10 * (1.0 - self.age * 6.0).max(0.0)
        } else if spiccato {
            let contact = (1.0 - self.age / self.contact_time).max(0.0);
            0.66 + 0.23 * brightness + 0.08 * self.impact * contact
        } else {
            0.67 + 0.29 * brightness - 0.07 * onset
        };
        let vibrato_entry = ((self.age - 0.065) * 3.3).clamp(0.0, 1.0);
        let tilt = if pizzicato {
            tilt
        } else {
            (tilt
                + 0.14 * (performance.pressure - 0.5)
                + 0.06 * (0.5 - performance.travel)
                + 0.12 * (performance.bite - 0.5) * onset)
                .clamp(0.35, 1.0)
        };
        let mut amplitudes = [0.0; PARTIALS];
        let mut falloff = 1.0;
        for index in 0..self.partials {
            let contact = if pizzicato { 1.0 } else { bow[index] };
            amplitudes[index] = self.weights[index] * contact * falloff;
            falloff *= tilt;
        }
        if self.partials > 0 {
            amplitudes[self.partials - 1] *= self.last_partial_gain;
        }
        let mut out = [0.0; 2];
        let desks = if pizzicato { 1..2 } else { 0..3 };
        for desk in desks {
            let vibrato = if pizzicato || spiccato {
                0.0
            } else {
                (self.vibrato[desk] * TAU).sin()
            };
            let modulation = vibrato * vibrato_entry * VIBRATO_DEPTH[desk] * performance.vibrato;
            let (sine, cosine) = (self.phase[desk] * TAU).sin_cos();
            let (mut partial_sine, mut partial_cosine) = (sine, cosine);
            let mut signal = 0.0;
            for amplitude in &amplitudes[..self.partials] {
                signal += partial_sine * amplitude;
                (partial_sine, partial_cosine) = (
                    partial_sine * cosine + partial_cosine * sine,
                    partial_cosine * cosine - partial_sine * sine,
                );
            }
            let detune = 1.0 + (DETUNE[desk] - 1.0) * performance.spread;
            self.phase[desk] += self.frequency
                * performance.tuning_ratio
                * detune
                * (1.0 + modulation)
                * inverse_rate;
            self.phase[desk] -= self.phase[desk].trunc();
            if spiccato {
                let delay = 0.35 * BOW_ENTRY_SECONDS[desk];
                signal *= ((self.age - delay) * 350.0).clamp(0.0, 1.0);
            } else if !pizzicato {
                self.vibrato[desk] += (VIBRATO_HZ[desk] + 0.32 * self.variation) * inverse_rate;
                self.vibrato[desk] -= self.vibrato[desk].trunc();
                let delay = BOW_ENTRY_SECONDS[desk] * (1.0 + 0.32 * self.variation);
                let entry = ((self.age - delay) * 70.0).clamp(0.0, 1.0);
                signal *= entry * (1.0 + 0.041 * vibrato * vibrato_entry);
            }
            let [left, right] = PAN[desk];
            let center = (left + right) * 0.5;
            out[0] += signal * (center + (left - center) * performance.spread);
            out[1] += signal * (center + (right - center) * performance.spread);
        }
        // The broadband scrape is strongest before the bow has settled.
        self.friction_low += (noise - self.friction_low) * (4400.0 * inverse_rate);
        self.friction_high += (noise - self.friction_high) * (25_000.0 * inverse_rate);
        let friction = self.friction_high - self.friction_low;
        let air = if pizzicato {
            friction * 0.34 * (1.0 - 70.0 * self.age).max(0.0)
        } else if spiccato {
            let impact = (1.0 - self.age * 85.0).max(0.0);
            friction * self.impact * impact
        } else {
            friction * (0.044 + 0.048 * brightness + 0.55 * onset * onset)
        };
        let air = if pizzicato {
            air
        } else {
            air * (0.30 + 1.40 * performance.bite)
                * (0.75 + 0.50 * performance.pressure)
                * (1.20 - 0.40 * performance.travel)
        };
        let scale = self.level * if pizzicato { 1.44 } else { 0.64 };
        [(out[0] + air) * scale, (out[1] + air) * scale]
    }
}

fn note_frequency(note: u32) -> f32 {
    440.0 * 2.0_f32.powf((note as f32 - 69.0) / 12.0)
}

fn partial_count(frequency: f32, rate: f32) -> usize {
    ((rate * 0.46 / frequency) as usize).min(PARTIALS)
}

fn bow_response(position: f32) -> [f32; PARTIALS] {
    // Distance from the bridge, as a fraction of the vibrating length.
    let contact = 0.30 - 0.265 * position;
    std::array::from_fn(|index| {
        let angle = (index + 1) as f32 * std::f32::consts::PI * contact;
        0.35 + 0.65 * angle.sin() / angle
    })
}

fn smoothing(rate: f32, seconds: f32) -> f32 {
    1.0 - (-1.0 / (rate * seconds)).exp()
}

pub struct StringsDSP {
    voices: Box<[Voice]>,
    waveguides: Box<[Waveguide]>,
    profile: Profile,
    waveguide_enabled: bool,
    bow_controls: bool,
    note_pressure_enabled: bool,
    pressure_ramp_frames: u32,
    rate: f32,
    sustain: bool,
    legato: bool,
    spiccato: bool,
    legato_voice: Option<usize>,
    legato_keys: [u8; 128],
    legato_pressure: [f64; 128],
    legato_count: usize,
    bow_position: f32,
    bow_target: f32,
    bow_table: [[f32; PARTIALS]; BOW_POSITIONS],
    brightness: f32,
    brightness_target: f32,
    reverb: f32,
    reverb_target: f32,
    expression: f32,
    expression_target: f32,
    control_smoothing: f32,
    fast_release: f32,
    room: Room,
    body: BodyResonance,
    performance: [f32; PERFORMANCE_DEFAULTS.len()],
    performance_targets: [f32; PERFORMANCE_DEFAULTS.len()],
    pitch: Ramp,
    strike: u32,
    noise: u32,
}

impl StringsDSP {
    pub(super) fn new(rate: f64, model: StringModel, revision: ModelRevision) -> Self {
        let rate = if rate.is_finite() {
            rate.clamp(44_100.0, 384_000.0) as f32
        } else {
            44_100.0
        };
        let profile = model.profile();
        let bow = model
            .bow_profile(revision)
            .map(|profile| BowJunction::new(rate, profile));
        let voices = if profile.body.is_some() { 8 } else { VOICES };
        Self {
            voices: vec![Voice::SILENT; voices].into_boxed_slice(),
            waveguides: {
                let minimum_pitch = note_frequency(profile.low) * 430.0 / 440.0 * 0.885;
                let length = ((rate / minimum_pitch).ceil() as usize + 2).next_power_of_two();
                (0..voices).map(|_| Waveguide::new(length, bow)).collect()
            },
            waveguide_enabled: true,
            bow_controls: bow.is_some(),
            note_pressure_enabled: bow.is_some() && revision == ModelRevision::BuiltinV3,
            pressure_ramp_frames: (rate * 0.012).ceil() as u32,
            rate,
            sustain: false,
            legato: false,
            spiccato: false,
            legato_voice: None,
            legato_keys: [0; 128],
            legato_pressure: [0.0; 128],
            legato_count: 0,
            bow_position: profile.bow_position,
            bow_target: profile.bow_position,
            bow_table: std::array::from_fn(|index| {
                bow_response(index as f32 / (BOW_POSITIONS - 1) as f32)
            }),

            brightness: profile.brightness,
            brightness_target: profile.brightness,
            reverb: 0.30,
            reverb_target: 0.30,
            expression: 1.0,
            expression_target: 1.0,
            control_smoothing: smoothing(rate, 0.018),
            fast_release: 1.0 - smoothing(rate, 0.009),
            room: Room::new(rate),
            body: BodyResonance::new(rate, profile.body),
            profile,
            performance: PERFORMANCE_DEFAULTS,
            performance_targets: PERFORMANCE_DEFAULTS,
            pitch: Ramp::new(1.0),
            strike: 0,
            noise: 0x792a_641b,
        }
    }

    pub(super) fn note_on(&mut self, note: u32, velocity: f32, pizzicato: bool) {
        if !(self.profile.low..=self.profile.high).contains(&note)
            || !velocity.is_finite()
            || velocity <= 0.0
        {
            return;
        }
        let articulation = if pizzicato {
            Articulation::Pizzicato
        } else if self.spiccato {
            Articulation::Spiccato
        } else {
            Articulation::Bowed
        };
        let is_legato = self.legato && articulation == Articulation::Bowed;
        if is_legato {
            self.remove_legato_key(note);
            self.legato_pressure[note as usize] = 0.0;
            self.legato_keys[self.legato_count] = note as u8;
            self.legato_count += 1;
            if let Some(slot) = self.legato_voice {
                self.retune_legato(slot, note);
                return;
            }
        }
        let available = self.voices.iter().position(|voice| !voice.active());
        for (index, voice) in self.voices.iter_mut().enumerate() {
            if self.legato_voice != Some(index)
                && voice.active()
                && voice.note == note
                && (voice.articulation == Articulation::Bowed || voice.articulation != articulation)
            {
                voice.gate = Gate::Released;
            }
        }
        let slot = available.unwrap_or_else(|| {
            self.voices
                .iter()
                .enumerate()
                .filter(|(index, _)| self.legato_voice != Some(*index))
                .min_by(|(_, a), (_, b)| {
                    let priority = |voice: &Voice| {
                        voice.level
                            + if voice.articulation == Articulation::Bowed
                                && voice.gate == Gate::Held
                            {
                                1.0
                            } else {
                                0.0
                            }
                    };
                    priority(a).total_cmp(&priority(b))
                })
                .unwrap()
                .0
        });
        if is_legato {
            self.legato_voice = Some(slot);
        }
        self.strike = self.strike.wrapping_add(1);
        let seed = self.strike.wrapping_mul(0x9e37_79b9) ^ note.wrapping_mul(0x85eb_ca6b);
        let variation = ((seed >> 16) as f32 / 32767.5) - 1.0;
        self.voices[slot] = Voice::new(
            note,
            velocity.min(1.0),
            articulation,
            self.rate,
            variation,
            &self.profile,
        );
        self.waveguides[slot].start(self.waveguide_enabled && articulation == Articulation::Bowed);
    }

    fn remove_legato_key(&mut self, note: u32) {
        let keys = &mut self.legato_keys[..self.legato_count];
        if let Some(index) = keys.iter().position(|key| u32::from(*key) == note) {
            keys.copy_within(index + 1.., index);
            self.legato_count -= 1;
        }
    }

    fn retune_legato(&mut self, slot: usize, note: u32) {
        self.voices[slot].retune(note, self.rate, self.performance_targets[3]);
        self.waveguides[slot].set_note_pressure(
            self.legato_pressure[note as usize],
            self.pressure_ramp_frames,
        );
    }

    pub(super) fn set_legato(&mut self, enabled: bool) {
        if self.legato != enabled {
            self.legato = enabled;
            self.legato_voice = None;
            self.legato_count = 0;
        }
    }

    pub(super) fn set_spiccato(&mut self, enabled: bool) {
        if self.spiccato != enabled {
            self.spiccato = enabled;
            self.legato_voice = None;
            self.legato_count = 0;
        }
    }

    pub(super) fn note_off(&mut self, note: u32) {
        self.remove_legato_key(note);
        if let Some(slot) = self.legato_voice {
            if self.voices[slot].note == note {
                if let Some(previous) = self.legato_keys[..self.legato_count].last() {
                    self.retune_legato(slot, u32::from(*previous));
                } else {
                    self.legato_voice = None;
                }
            }
        }
        for voice in &mut self.voices {
            if voice.note == note && voice.gate == Gate::Held {
                if self.profile.body.is_some() && voice.articulation == Articulation::Pizzicato {
                    continue;
                }
                voice.gate = if self.sustain {
                    Gate::Pedal
                } else {
                    Gate::Released
                };
            }
        }
    }

    pub(super) fn sustain(&mut self, amount: f32) {
        self.sustain = amount >= 0.5;
        if !self.sustain {
            for voice in &mut self.voices {
                if voice.gate == Gate::Pedal {
                    voice.gate = Gate::Released;
                }
            }
        }
    }

    pub(super) fn set_pitch_ratio(&mut self, ratio: f64) {
        self.pitch.set(ratio, (self.rate * 0.005).ceil() as u32);
    }

    pub(super) fn all_off(&mut self) {
        self.sustain = false;
        self.legato_voice = None;
        self.legato_count = 0;
        self.expression_target = 1.0;
        self.pitch = Ramp::new(1.0);
        self.voices.fill(Voice::SILENT);
        self.room.clear();
        self.body.clear();
    }

    pub(super) fn active_voice_count(&self) -> usize {
        self.voices.iter().filter(|voice| voice.active()).count()
    }

    pub(super) fn set_brightness(&mut self, amount: f32) {
        self.brightness_target = amount;
    }

    pub(super) fn set_expression(&mut self, amount: f32) {
        self.expression_target = amount;
    }

    pub(super) fn set_bow(&mut self, number: u8, value: ControlValue) {
        if self.bow_controls {
            match number {
                2 => self.performance_targets[4] = value.unit() as f32,
                4 => self.bow_target = value.unit() as f32,
                5 => self.performance_targets[10] = value.bipolar() as f32,
                _ => {}
            }
        }
    }

    pub(super) fn set_note_pressure(&mut self, note: u8, value: ControlValue) {
        if !self.note_pressure_enabled {
            return;
        }
        let amount = value.unit();
        if self.legato_keys[..self.legato_count].contains(&note) {
            self.legato_pressure[usize::from(note)] = amount;
        }
        for (voice, guide) in self.voices.iter().zip(&mut self.waveguides) {
            if guide.active && voice.gate == Gate::Held && voice.note == u32::from(note) {
                guide.set_note_pressure(amount, self.pressure_ramp_frames);
            }
        }
    }

    pub(super) fn reset_bow(&mut self) {
        if self.bow_controls {
            self.bow_target = self.profile.bow_position;
            self.performance_targets[4] = PERFORMANCE_DEFAULTS[4];
            self.performance_targets[10] = PERFORMANCE_DEFAULTS[10];
            self.legato_pressure.fill(0.0);
            for guide in &mut self.waveguides {
                guide.set_note_pressure(0.0, self.pressure_ramp_frames);
            }
        }
    }

    pub(super) fn disable_room(&mut self) {
        self.reverb = 0.0;
        self.reverb_target = 0.0;
    }

    pub(super) fn render_frame(&mut self) -> [f32; 2] {
        self.brightness += (self.brightness_target - self.brightness) * self.control_smoothing;
        self.reverb += (self.reverb_target - self.reverb) * self.control_smoothing;
        self.expression += (self.expression_target - self.expression) * self.control_smoothing;

        self.bow_position += (self.bow_target - self.bow_position) * self.control_smoothing;
        let lookup = self.bow_position * (BOW_POSITIONS - 1) as f32;
        let index = (lookup as usize).min(BOW_POSITIONS - 2);
        let fraction = lookup - index as f32;
        let mut bow = None;
        let bow_response = || {
            std::array::from_fn(|partial| {
                let a = self.bow_table[index][partial];
                a + (self.bow_table[index + 1][partial] - a) * fraction
            })
        };

        for (value, target) in self.performance.iter_mut().zip(self.performance_targets) {
            *value += (target - *value) * self.control_smoothing;
        }
        let [
            expression,
            vibrato,
            bite,
            _,
            pressure,
            body_mix,
            spread,
            volume,
            travel,
            tuning,
            speed,
        ] = self.performance;
        let performance = BowPerformance {
            vibrato,
            bite,
            pressure,
            spread,
            travel,
            tuning_ratio: (430.0 + 20.0 * tuning) / 440.0 * self.pitch.tick() as f32,
        };

        let mut mix = [0.0; 2];
        let mut body_inputs = [[0.0; 2]; 3];
        let inverse_rate = self.rate.recip();
        let expression = expression * self.expression;
        let bow_gain = expression * expression;
        let bow_brightness = self.brightness * (0.68 + 0.32 * expression);
        let contact = 0.30 - 0.265 * self.bow_position;
        for (voice, guide) in self.voices.iter_mut().zip(&mut self.waveguides) {
            if voice.active() {
                self.noise ^= self.noise << 13;
                self.noise ^= self.noise >> 17;
                self.noise ^= self.noise << 5;
                let noise = self.noise as i32 as f32 * (1.0 / 2_147_483_648.0);
                let (brightness, gain) = if voice.articulation == Articulation::Pizzicato {
                    (self.brightness, expression)
                } else {
                    (bow_brightness, bow_gain)
                };
                let [left, right] = if guide.active {
                    voice.sample_waveguide(
                        guide,
                        self.rate,
                        self.fast_release,
                        brightness,
                        speed,
                        contact,
                        &performance,
                    )
                } else {
                    voice.sample(
                        inverse_rate,
                        brightness,
                        self.fast_release,
                        noise,
                        bow.get_or_insert_with(bow_response),
                        &performance,
                    )
                };
                let [left, right] = [left * gain, right * gain];
                mix[0] += left;
                mix[1] += right;
                // Use the live frequency after stepping any legato pitch glide.
                if self.profile.body.is_none() {
                    let weights =
                        BodyResonance::weights(voice.frequency * performance.tuning_ratio);
                    for (input, weight) in body_inputs.iter_mut().zip(weights) {
                        input[0] += left * weight;
                        input[1] += right * weight;
                    }
                }
            }
        }

        if self.profile.body.is_some() {
            body_inputs[0] = mix;
        }
        for (direct, body) in mix.iter_mut().zip(self.body.render(body_inputs)) {
            *direct += body * body_mix;
        }
        let [left, right] = self.room.render(mix, self.reverb);
        let limit = |sample: f32| {
            let shaped = sample / (1.0 + 0.65 * sample.abs());
            // Preserve the normal mix curve and reserve headroom for loud chords.
            let excess = (shaped.abs() - 0.90).max(0.0);
            shaped.signum() * (shaped.abs().min(0.90) + excess / (1.0 + 10.0 * excess))
        };
        [limit(left) * volume, limit(right) * volume]
    }
}
