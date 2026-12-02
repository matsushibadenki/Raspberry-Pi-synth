//! Delay-line bore models with breath-driven jet, reed, or lip excitation.

use crate::{audio::StereoFrame, ramp::Ramp};

mod excitation;
use excitation::Mouth;

use super::ModelRevision;
use super::brass::{Brass, SLIDE_EXTENSION, VALVE_EXTENSIONS};
use super::woodwinds::Woodwind;

const VOICES: usize = 8;
const MIN_BEND_RATIO: f64 = 0.890_898_718;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum WindModel {
    Flute,
    Clarinet,
    Oboe,
    Bassoon,
    Trumpet,
    Horn,
    Trombone,
    Tuba,
}

#[derive(Clone, Copy)]
enum Exciter {
    Jet,
    Reed,
    Lip,
    ClarinetReed,
    TrumpetLip,
}

struct Bore {
    exciter: Exciter,
    // The inverted loop has a half-period delay and favors odd harmonics.
    period: f64,
    polarity: f32,
    cutoff: f64,
    drive: f32,
    noise: f32,
    attack_ms: u32,
    release_ms: u32,
}

impl WindModel {
    fn bore(self) -> Bore {
        use Exciter::{Jet, Lip, Reed};
        let (exciter, inverted, cutoff, drive, noise, attack_ms, release_ms) = match self {
            Self::Flute => (Jet, false, 4_400.0, 1.22, 0.040, 33, 95),
            Self::Clarinet => (Reed, true, 4_200.0, 1.26, 0.009, 18, 85),
            Self::Oboe => (Reed, false, 7_200.0, 1.46, 0.011, 23, 78),
            Self::Bassoon => (Reed, false, 2_600.0, 1.36, 0.008, 30, 108),
            Self::Trumpet => (Lip, false, 9_000.0, 1.74, 0.006, 12, 105),
            Self::Horn => (Lip, false, 2_700.0, 1.42, 0.008, 34, 125),
            Self::Trombone => (Lip, false, 5_500.0, 1.58, 0.010, 21, 112),
            Self::Tuba => (Lip, false, 1_800.0, 1.48, 0.009, 42, 145),
        };
        Bore {
            exciter,
            period: if inverted { 0.5 } else { 1.0 },
            polarity: if inverted { -1.0 } else { 1.0 },
            cutoff,
            drive,
            noise,
            attack_ms,
            release_ms,
        }
    }
}

#[derive(Clone, Copy)]
struct NoteBore {
    period: f64,
    inverse_loss: f64,
    vent_position: f64,
    vent_radiation: f64,
    drive: f64,
    lip_tuning: f64,
    register_opening: f64,
}

struct Voice {
    line: Vec<f32>,
    cursor: usize,
    written: usize,
    note: Option<u8>,
    order: u64,
    period: Ramp,
    inverse_loss: Ramp,
    vent_position: Ramp,
    vent_radiation: Ramp,
    drive: Ramp,
    lip_tuning: Ramp,
    lip_state: [f32; 2],
    mouth: Mouth,
    register_opening: Ramp,
    velocity: Ramp,
    tongue: Ramp,
    envelope: Ramp,
    last: f32,
    stolen_tail: Ramp,
    filtered: f32,
    loop_dc: f32,
    output_dc: f32,
    noise: u32,
    key_down: bool,
}

impl Voice {
    fn new(capacity: usize, seed: u32) -> Self {
        Self {
            line: vec![0.0; capacity],
            cursor: 0,
            written: 0,
            note: None,
            order: 0,
            period: Ramp::new(0.0),
            inverse_loss: Ramp::new(1.0),
            vent_position: Ramp::new(0.0),
            vent_radiation: Ramp::new(0.0),
            drive: Ramp::new(1.0),
            lip_tuning: Ramp::new(0.0),
            lip_state: [0.0; 2],
            mouth: Mouth::default(),
            register_opening: Ramp::new(0.0),
            velocity: Ramp::new(0.0),
            tongue: Ramp::new(0.0),
            envelope: Ramp::new(0.0),
            last: 0.0,
            stolen_tail: Ramp::new(0.0),
            filtered: 0.0,
            loop_dc: 0.0,
            output_dc: 0.0,
            noise: seed,
            key_down: false,
        }
    }

    fn start(
        &mut self,
        note: u8,
        bore: NoteBore,
        velocity: f64,
        order: u64,
        attack: u32,
        fade: u32,
    ) {
        self.stolen_tail = Ramp::new(self.stolen_tail.value + f64::from(self.last));
        self.stolen_tail.set(0.0, fade);
        self.last = 0.0;
        self.written = 0;
        self.filtered = 0.0;
        self.loop_dc = 0.0;
        self.output_dc = 0.0;
        self.note = Some(note);
        self.order = order;
        self.period = Ramp::new(bore.period);
        self.inverse_loss = Ramp::new(bore.inverse_loss);
        self.vent_position = Ramp::new(bore.vent_position);
        self.vent_radiation = Ramp::new(bore.vent_radiation);
        self.drive = Ramp::new(bore.drive);
        self.lip_tuning = Ramp::new(bore.lip_tuning);
        self.lip_state = [0.0; 2];
        self.mouth = Mouth::default();
        self.register_opening = Ramp::new(bore.register_opening);
        self.velocity = Ramp::new(velocity);
        self.tongue = Ramp::new(0.0);
        self.key_down = true;
        self.envelope = Ramp::new(0.0);
        self.envelope.set(1.0, attack);
    }

    fn retune(&mut self, note: u8, bore: NoteBore, velocity: f64, frames: u32) {
        self.note = Some(note);
        self.period.set(bore.period, frames);
        self.inverse_loss.set(bore.inverse_loss, frames);
        self.vent_position.set(bore.vent_position, frames);
        self.vent_radiation.set(bore.vent_radiation, frames);
        self.drive.set(bore.drive, frames);
        self.lip_tuning.set(bore.lip_tuning, frames);
        self.register_opening.set(bore.register_opening, frames);
        self.velocity.set(velocity, frames);
    }

    fn tongue(&mut self, velocity: f64, strength: f64, frames: u32) {
        self.tongue = Ramp::new(strength * (0.25 + 0.75 * velocity));
        self.tongue.set(0.0, frames);
    }

    fn delay(&self, frames: f64) -> f32 {
        let age = frames as usize;
        if age > self.written {
            return 0.0;
        }
        let index = self.cursor.wrapping_sub(age);
        let a = self.line[index & (self.line.len() - 1)];
        let b = if age < self.written {
            self.line[index.wrapping_sub(1) & (self.line.len() - 1)]
        } else {
            0.0
        };
        a + (b - a) * frames.fract() as f32
    }

    fn sample(&mut self, bore: &Bore, frame: &WindFrame) -> f32 {
        let tail = self.stolen_tail.tick() as f32;
        if self.note.is_none() {
            return tail;
        }
        let envelope = self.envelope.tick() as f32;
        if envelope == 0.0 && self.envelope.target == 0.0 {
            self.note = None;
            self.last = 0.0;
            return tail;
        }
        let inverse_loss = (self.inverse_loss.tick() * frame.inverse_tone).max(1.0);
        let period = (self.period.tick() * frame.period_scale - (inverse_loss - 1.0)).max(2.0);
        let reflected = self.delay(period) * bore.polarity;
        self.filtered += (reflected - self.filtered) / inverse_loss as f32;
        self.loop_dc += frame.dc_loss * (self.filtered - self.loop_dc);
        let mut reflected = self.filtered - self.loop_dc;
        if matches!(bore.exciter, Exciter::ClarinetReed) {
            reflected = self.mouth.register(
                reflected,
                self.register_opening.tick() as f32,
                frame.register_loss,
            );
        }
        let pressure = envelope * (0.25 + self.velocity.tick() as f32 * 0.75) * frame.pressure;
        // The nonlinear return clamps the bore energy. The jet is rounded,
        // reeds close asymmetrically, and lips use a brighter pressure curve.
        let tongue = self.tongue.tick() as f32 * frame.pressure;
        let drive = 0.96 + bore.drive * self.drive.tick() as f32 * (pressure + 0.12 * tongue);
        let coupled = reflected * drive;
        let excitation = match bore.exciter {
            Exciter::Jet => coupled / (1.0 + coupled.powi(2)),
            Exciter::Reed => coupled / (1.0 + (coupled + frame.reed_bias).abs()),
            Exciter::ClarinetReed => {
                self.mouth
                    .clarinet(pressure, reflected, coupled, frame.mouth_tuning)
            }
            Exciter::TrumpetLip => self.mouth.trumpet(
                pressure,
                reflected,
                coupled,
                self.lip_tuning.tick() as f32 * frame.lip_scale,
                frame.lip_damping,
                frame.mouth_tuning,
            ),
            Exciter::Lip => {
                // The pressure difference drives a damped lip resonator. Its
                // displacement modulates the opening into the bore.
                let g = self.lip_tuning.tick() as f32 * frame.lip_scale;
                let damping = frame.lip_damping;
                let [band, low] = self.lip_state;
                let difference = pressure - reflected - low;
                let next_band = (band + g * difference) / (1.0 + g * (g + damping));
                let next_low = low + g * next_band;
                self.lip_state = [2.0 * next_band - band, 2.0 * next_low - low];
                let opening = (pressure + frame.lip_mix * next_band * damping).max(0.0);
                let jet = coupled + frame.lip_mix * next_band * (0.2 + opening);
                jet / (1.0 + (0.7 - 0.35 * pressure) * jet.abs())
            }
        };
        self.noise ^= self.noise << 13;
        self.noise ^= self.noise >> 17;
        self.noise ^= self.noise << 5;
        let turbulence = self.noise as i32 as f32 * (1.0 / 2_147_483_648.0);
        let signal = excitation + turbulence * (bore.noise * pressure + 0.06 * tongue);
        self.line[self.cursor] = signal;
        self.cursor = (self.cursor + 1) & (self.line.len() - 1);
        self.written = (self.written + 1).min(self.line.len());
        let vent = self.vent_radiation.tick() as f32;
        let position = self.vent_position.tick();
        let radiated = if vent == 0.0 {
            signal
        } else {
            signal + vent * (signal - self.delay((period * position).max(1.0)))
        };
        self.output_dc += frame.dc_loss * (radiated - self.output_dc);
        self.last = (radiated - self.output_dc) * envelope * frame.pressure;
        self.last + tail
    }
}

struct WindFrame {
    mouth_tuning: f32,
    register_loss: f32,
    period_scale: f64,
    lip_scale: f32,
    lip_damping: f32,
    lip_mix: f32,
    pressure: f32,
    inverse_tone: f64,
    reed_bias: f32,
    dc_loss: f32,
}

/// Eight independently excited bores. Delay storage is reserved at construction.
pub struct WindEngine {
    bore: Bore,
    brass: Option<Brass>,
    mouth_tuning: f32,
    register_loss: f32,
    lip_tension: Ramp,
    range: std::ops::RangeInclusive<u8>,
    reed_bias: f32,
    valves: [bool; 3],
    tube_length: Ramp,
    notes: [NoteBore; 128],
    voices: [Voice; VOICES],
    pitch: Ramp,
    pressure: Ramp,
    tone: Ramp,
    dc_loss: f32,
    attack: u32,
    release: u32,
    smoothing: u32,
    fade: u32,
    order: u64,
    sustain: bool,
    legato: bool,
    lead: Option<usize>,
    keys: Vec<(u8, f64)>,
    tongue: f64,
    tongue_frames: u32,
    legato_frames: u32,
}

impl WindEngine {
    pub fn new(rate: u32, model: WindModel) -> Option<Self> {
        Self::with_revision(rate, model, ModelRevision::default())
    }

    pub(super) fn with_revision(
        rate: u32,
        model: WindModel,
        revision: ModelRevision,
    ) -> Option<Self> {
        if !(44_100..=384_000).contains(&rate) {
            return None;
        }
        let mut bore = model.bore();
        let rate_hz = f64::from(rate);
        let mut resonance_hz = 0.0;
        if revision == ModelRevision::BuiltinV2 {
            match model {
                WindModel::Clarinet => {
                    bore.exciter = Exciter::ClarinetReed;
                    resonance_hz = 1850.0;
                }
                WindModel::Trumpet => {
                    bore.exciter = Exciter::TrumpetLip;
                    resonance_hz = 820.0;
                }
                _ => {}
            }
        }
        let clarinet = matches!(bore.exciter, Exciter::ClarinetReed);
        let woodwind = Woodwind::new(model);
        let brass = Brass::new(model);
        let (low, high, tongue_ms, legato_ms) = match (woodwind, brass) {
            (Some(profile), _) => (
                profile.low,
                profile.high,
                profile.tongue_ms,
                profile.legato_ms,
            ),
            (_, Some(profile)) => (
                profile.low,
                profile.high,
                profile.tongue_ms,
                profile.legato_ms,
            ),
            _ => return None,
        };
        let notes: [NoteBore; 128] = std::array::from_fn(|note| {
            let frequency = 440.0 * 2_f64.powf((note as f64 - 69.0) / 12.0);
            let fingering = woodwind.map(|profile| {
                if clarinet {
                    profile.clarinet_fingering(note as u8)
                } else {
                    profile.fingering(note as u8)
                }
            });
            if let Some(profile) = brass {
                let register = profile.register(note as u8);
                let lip_frequency = (frequency * profile.lip_ratio).min(rate_hz * 0.2);
                return NoteBore {
                    period: rate_hz / frequency,
                    inverse_loss: Self::coefficient(
                        rate_hz,
                        bore.cutoff * (0.65 + 0.65 * register),
                    )
                    .recip(),
                    vent_position: profile.bell_position,
                    vent_radiation: profile.bell_radiation * (0.60 + 0.80 * register),
                    drive: 1.12 - 0.22 * register,
                    lip_tuning: (std::f64::consts::PI * lip_frequency / rate_hz).tan(),
                    register_opening: 0.0,
                };
            }
            let loss = fingering.as_ref().map_or(1.0, |value| value.loss);
            let reed_delay = if clarinet {
                // Initial pitch compensation for the phase of the reed junction
                // and the open vent. Scale with the sample rate, including during bends.
                if note >= 69 {
                    4e-6 + 0.0050 / frequency
                } else {
                    6e-6 + 0.0017 / frequency
                }
            } else {
                0.0
            };
            NoteBore {
                period: rate_hz * bore.period / frequency + rate_hz * reed_delay,
                inverse_loss: Self::coefficient(rate_hz, bore.cutoff * loss).recip(),
                vent_position: fingering
                    .as_ref()
                    .map_or(0.0, |value| f64::from(value.vent_position)),
                vent_radiation: fingering
                    .as_ref()
                    .map_or(0.0, |value| f64::from(value.vent_radiation)),
                drive: fingering
                    .as_ref()
                    .map_or(1.0, |value| f64::from(value.drive)),
                lip_tuning: 0.0,
                register_opening: if clarinet {
                    // Concert A4 starts the clarion register in the standard B-flat profile.
                    match note {
                        0..=68 => 0.0,
                        69..=84 => 0.051,
                        _ => 0.085,
                    }
                } else {
                    0.0
                },
            }
        });
        let max_period =
            notes[usize::from(low)].period * brass.map_or(1.0, Brass::max_length) / MIN_BEND_RATIO;
        let capacity = (max_period.ceil() as usize + 4).next_power_of_two();
        Some(Self {
            voices: std::array::from_fn(|i| {
                Voice::new(capacity, 0x54ac_9761 ^ (i as u32 + 1) * 7919)
            }),
            brass,
            mouth_tuning: (std::f64::consts::PI * resonance_hz / rate_hz).tan() as f32,
            register_loss: Self::coefficient(rate_hz, 320.0) as f32,
            lip_tension: Ramp::new(1.0),
            range: low..=high,
            reed_bias: woodwind.map_or(0.10, |profile| profile.reed_bias),
            valves: [false; 3],
            tube_length: Ramp::new(1.0),
            notes,
            pressure: Ramp::new(0.6),
            pitch: Ramp::new(1.0),
            tone: Ramp::new(1.0),
            dc_loss: Self::coefficient(rate_hz, 6.0) as f32,
            attack: (rate * bore.attack_ms).div_ceil(1_000),
            release: (rate * bore.release_ms).div_ceil(1_000),
            smoothing: rate.div_ceil(100),
            fade: rate.div_ceil(200),
            order: 0,
            sustain: false,
            legato: false,
            lead: None,
            keys: Vec::with_capacity(128),
            tongue: 0.65,
            tongue_frames: (rate * tongue_ms).div_ceil(1_000),
            legato_frames: (rate * legato_ms).div_ceil(1_000),
            bore,
        })
    }

    pub fn set_pressure(&mut self, amount: f64) {
        if (0.0..=1.0).contains(&amount) {
            self.pressure.set(amount, self.smoothing);
        }
    }

    pub fn set_tone(&mut self, amount: f64) {
        if (0.0..=1.0).contains(&amount) {
            self.tone.set(0.45 + amount * 1.1, self.smoothing);
        }
    }

    pub fn set_pitch_ratio(&mut self, ratio: f64) {
        if (MIN_BEND_RATIO..=1.122_463).contains(&ratio) {
            self.pitch.set(ratio, self.smoothing);
        }
    }

    pub fn set_legato(&mut self, enabled: bool) {
        if self.legato != enabled {
            self.legato = enabled;
            self.lead = None;
            self.keys.clear();
        }
    }

    pub fn set_tongue(&mut self, amount: f64) {
        if (0.0..=1.0).contains(&amount) {
            self.tongue = amount;
        }
    }

    pub fn set_valve(&mut self, valve: usize, pressed: bool) {
        if self.brass.is_some_and(|profile| !profile.slide) {
            self.valves[valve] = pressed;
            let extension: f64 = VALVE_EXTENSIONS
                .into_iter()
                .zip(self.valves)
                .filter_map(|(length, pressed)| pressed.then_some(length))
                .sum();
            self.tube_length.set(1.0 + extension, self.smoothing);
        }
    }

    pub fn set_lip_tension(&mut self, amount: f64) {
        if matches!(self.bore.exciter, Exciter::TrumpetLip) && (0.0..=1.0).contains(&amount) {
            self.lip_tension.set(0.83 + 0.34 * amount, self.smoothing);
        }
    }

    pub fn set_slide(&mut self, position: f64) {
        if self.brass.is_some_and(|profile| profile.slide) && (0.0..=1.0).contains(&position) {
            self.tube_length
                .set(1.0 + position * SLIDE_EXTENSION, self.smoothing);
        }
    }

    pub fn reset_tube(&mut self) {
        self.valves = [false; 3];
        self.tube_length.set(1.0, self.smoothing);
    }

    pub fn note_on(&mut self, note: u8, velocity: f64) {
        if !self.range.contains(&note) || !(0.0..=1.0).contains(&velocity) {
            return;
        }
        if velocity == 0.0 {
            self.note_off(note);
            return;
        }
        let bore = self.notes[usize::from(note)];
        if self.legato {
            self.keys.retain(|&(key, _)| key != note);
            self.keys.push((note, velocity));
            if let Some(lead) = self.lead {
                let voice = &mut self.voices[lead];
                let repeated = voice.note == Some(note);
                voice.retune(note, bore, velocity, self.legato_frames);
                if repeated {
                    voice.tongue(velocity, self.tongue, self.tongue_frames);
                }
                return;
            }
        }
        let index = self
            .voices
            .iter()
            .position(|voice| voice.note == Some(note))
            .unwrap_or_else(|| {
                self.voices
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, voice)| (voice.note.is_some(), voice.key_down, voice.order))
                    .expect("fixed voice pool")
                    .0
            });
        self.order = self.order.wrapping_add(1);
        let voice = &mut self.voices[index];
        voice.start(note, bore, velocity, self.order, self.attack, self.fade);
        voice.tongue(velocity, self.tongue, self.tongue_frames);
        if self.legato {
            self.lead = Some(index);
        }
    }

    pub fn note_off(&mut self, note: u8) {
        self.keys.retain(|&(key, _)| key != note);
        if let Some(lead) = self.lead {
            let voice = &mut self.voices[lead];
            if voice.note == Some(note) {
                if let Some(&(previous, velocity)) = self.keys.last() {
                    voice.retune(
                        previous,
                        self.notes[usize::from(previous)],
                        velocity,
                        self.legato_frames,
                    );
                    return;
                }
                self.lead = None;
            }
        }
        if let Some(voice) = self
            .voices
            .iter_mut()
            .find(|voice| voice.note == Some(note))
        {
            voice.key_down = false;
            if !self.sustain {
                voice.envelope.set(0.0, self.release);
            }
        }
    }

    pub fn sustain(&mut self, enabled: bool) {
        self.sustain = enabled;
        if !enabled {
            for voice in self.voices.iter_mut().filter(|voice| !voice.key_down) {
                voice.envelope.set(0.0, self.release);
            }
        }
    }

    pub fn active_voice_count(&self) -> usize {
        self.voices
            .iter()
            .filter(|voice| voice.note.is_some())
            .count()
    }

    pub fn reset(&mut self) {
        self.sustain = false;
        self.lead = None;
        self.keys.clear();
        self.pitch = Ramp::new(1.0);
        for voice in &mut self.voices {
            voice.note = None;
            voice.key_down = false;
            voice.last = 0.0;
            voice.envelope = Ramp::new(0.0);
            voice.stolen_tail = Ramp::new(0.0);
        }
    }

    pub fn render(&mut self, frames: &mut [StereoFrame]) {
        if self
            .voices
            .iter()
            .all(|voice| voice.note.is_none() && voice.stolen_tail.value == 0.0)
        {
            self.pitch.advance(frames.len());
            self.pressure.advance(frames.len());
            self.tone.advance(frames.len());
            self.tube_length.advance(frames.len());
            self.lip_tension.advance(frames.len());
            frames.fill([0.0; 2]);
            return;
        }
        let (lip_damping, lip_mix) = self
            .brass
            .map_or((0.0, 0.0), |profile| (profile.lip_damping, profile.lip_mix));
        for frame in frames {
            let period_scale = self.tube_length.tick() / self.pitch.tick();
            let control = WindFrame {
                mouth_tuning: self.mouth_tuning,
                register_loss: self.register_loss,
                period_scale,
                lip_scale: if self.brass.is_some() {
                    (period_scale.recip() * self.lip_tension.tick()) as f32
                } else {
                    1.0
                },
                lip_damping,
                lip_mix,
                pressure: self.pressure.tick() as f32,
                inverse_tone: self.tone.tick().recip(),
                reed_bias: self.reed_bias,
                dc_loss: self.dc_loss,
            };
            let mut sum = 0.0;
            for voice in &mut self.voices {
                sum += voice.sample(&self.bore, &control);
            }
            *frame = [0.16 * sum; 2];
        }
    }

    fn coefficient(rate: f64, cutoff: f64) -> f64 {
        1.0 - (-std::f64::consts::TAU * cutoff / rate).exp()
    }
}
