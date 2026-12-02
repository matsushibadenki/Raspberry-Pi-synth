//! Struck resonators with instrument-specific frequency and damping profiles.

use crate::{audio::StereoFrame, ramp::Ramp};

mod timpani;
use timpani::{Head, Pulse};

use super::ModelRevision;

const VOICES: usize = 8;
const MODES: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum PercussionModel {
    Timpani,
    SnareDrum,
    BassDrum,
    Xylophone,
    Glockenspiel,
    Cymbal,
}

struct Profile {
    ratios: [f64; MODES],
    gains: [f64; MODES],
    seconds: [f64; MODES],
    strike_shape: [f64; MODES],
    noise: Option<NoiseProfile>,
    choke_ms: u32,
}

#[derive(Clone, Copy)]
struct NoiseProfile {
    level: f64,
    seconds: f64,
    band: [f64; 2],
    coupling: f64,
}

impl PercussionModel {
    fn profile(self) -> Profile {
        let (ratios, gains, seconds) = match self {
            Self::Timpani => (
                [0.65, 1.0, 1.50, 2.00, 2.48, 2.98, 3.53, 4.08],
                [0.28, 1.0, 0.58, 0.31, 0.20, 0.13, 0.10, 0.06],
                [0.13, 1.35, 1.0, 0.70, 0.57, 0.47, 0.35, 0.24],
            ),
            Self::SnareDrum => (
                [1.0, 1.37, 1.59, 2.02, 2.41, 3.12, 4.21, 5.79],
                [0.61, 0.26, 0.28, 0.23, 0.21, 0.17, 0.12, 0.10],
                [0.24, 0.16, 0.15, 0.12, 0.11, 0.10, 0.08, 0.06],
            ),
            Self::BassDrum => (
                [1.0, 1.27, 1.64, 2.14, 2.66, 3.40, 4.53, 6.31],
                [1.0, 0.32, 0.26, 0.16, 0.11, 0.07, 0.04, 0.02],
                [0.90, 0.43, 0.31, 0.24, 0.19, 0.14, 0.10, 0.08],
            ),
            Self::Xylophone => (
                [1.0, 3.00, 6.10, 9.75, 13.4, 16.2, 20.3, 24.1],
                [1.0, 0.34, 0.20, 0.15, 0.08, 0.06, 0.04, 0.02],
                [0.32, 0.20, 0.14, 0.10, 0.08, 0.07, 0.04, 0.03],
            ),
            Self::Glockenspiel => (
                [1.0, 2.76, 5.40, 8.93, 13.34, 18.6, 24.7, 31.7],
                [1.0, 0.38, 0.28, 0.17, 0.13, 0.07, 0.04, 0.02],
                [2.20, 1.35, 0.96, 0.62, 0.45, 0.25, 0.17, 0.10],
            ),
            Self::Cymbal => (
                [1.71, 2.53, 3.62, 5.01, 6.71, 8.89, 11.47, 14.38],
                [0.34, 0.38, 0.50, 0.48, 0.40, 0.30, 0.25, 0.22],
                [3.40, 3.70, 2.85, 2.10, 1.62, 1.20, 0.80, 0.58],
            ),
        };
        // Signed values approximate radial nodes and antinodes along the
        // strike path. Zero leaves the legacy bar instruments unchanged.
        let (strike_shape, noise, choke_ms) = match self {
            Self::Timpani => ([-1.0, 1.0, 0.90, 0.87, 0.76, 0.68, -0.48, 0.35], None, 100),
            Self::SnareDrum => (
                [-0.72, 0.70, -0.46, 0.54, 0.82, -0.42, 0.54, 0.72],
                Some(NoiseProfile {
                    level: 0.82,
                    seconds: 0.24,
                    band: [850.0, 10_000.0],
                    coupling: 0.9,
                }),
                45,
            ),
            Self::BassDrum => (
                [-0.90, -0.45, 0.60, 0.30, 0.55, -0.30, 0.45, 0.52],
                Some(NoiseProfile {
                    level: 0.38,
                    seconds: 0.055,
                    band: [200.0, 4_000.0],
                    coupling: 0.0,
                }),
                75,
            ),
            Self::Cymbal => (
                [0.90, 0.64, 0.75, -0.52, -0.72, 0.52, -0.75, -0.88],
                Some(NoiseProfile {
                    level: 0.90,
                    seconds: 2.10,
                    band: [1_800.0, 15_000.0],
                    coupling: 0.0,
                }),
                65,
            ),
            _ => ([0.0; MODES], None, 0),
        };
        Profile {
            ratios,
            gains,
            seconds,
            strike_shape,
            noise,
            choke_ms,
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Mode {
    previous: f64,
    current: f64,
    rotation: f64,
    damping: f64,
    impulse: f64,
}

impl Mode {
    fn tick(&mut self) -> f64 {
        let next = self.rotation * self.current - self.damping * self.previous;
        self.previous = self.current;
        self.current = next;
        next
    }
}

#[derive(Clone, Copy, Default)]
struct NoteModes {
    modes: [Mode; MODES],
    count: usize,
    duration: u32,
}

#[derive(Default)]
struct Voice {
    modes: [Mode; MODES],
    count: usize,
    remaining: u32,
    last: f64,
    tail: Option<Ramp>,
    pulse: Option<Pulse>,
    choke: Option<Ramp>,
    roll: Option<Roll>,
    noise_level: f64,
    noise_remaining: u32,
    noise_state: u32,
    noise_filter: [f64; 2],
}

struct Roll {
    note: u8,
    velocity: f64,
    next: u32,
    alternate: bool,
}

struct Noise {
    profile: NoiseProfile,
    coefficients: [f64; 2],
    radius: f64,
    output_gain: f64,
    duration: u32,
}

impl Noise {
    fn sample(&self, voice: &mut Voice, membrane: f64) -> f64 {
        if voice.noise_remaining == 0 {
            return 0.0;
        }
        voice.noise_remaining -= 1;
        voice.noise_state ^= voice.noise_state << 13;
        voice.noise_state ^= voice.noise_state >> 17;
        voice.noise_state ^= voice.noise_state << 5;
        let white = f64::from(voice.noise_state as i32) * (1.0 / 2_147_483_648.0);
        for (state, coefficient) in voice.noise_filter.iter_mut().zip(self.coefficients) {
            *state += coefficient * (white - *state);
        }
        voice.noise_level *= self.radius;
        let response = 1.0 + self.profile.coupling * membrane.abs().min(1.0);
        (voice.noise_filter[1] - voice.noise_filter[0])
            * voice.noise_level
            * response
            * self.output_gain
    }
}

struct Articulation {
    position: f64,
    interval: u32,
    roll_enabled: bool,
    muted: bool,
    choke_frames: u32,
}

impl Articulation {
    fn strike(
        &self,
        voice: &mut Voice,
        note: &NoteModes,
        profile: &Profile,
        noise: Option<&Noise>,
        head: Option<&Head>,
        position: f64,
        velocity: f64,
    ) {
        if let Some(head) = head {
            voice.pulse = Some(head.strike(note, position, velocity));
        } else {
            for (i, mode) in voice.modes[..voice.count].iter_mut().enumerate() {
                let shape = profile.strike_shape[i];
                let spatial = if shape == 0.0 {
                    1.0
                } else {
                    let radial = 2.0 * position - 1.0;
                    let edge_loss = if profile.noise.is_none() {
                        1.0 - 0.72 * position.powi(4)
                    } else {
                        1.0
                    };
                    (0.75 + shape * radial * 0.70) * edge_loss
                };
                let hardness = 1.0 - (i as f64 / MODES as f64) * (1.0 - velocity);
                // Add an impulse to the running mode, preserving the previous strike.
                mode.previous += note.modes[i].impulse * spatial * velocity * hardness;
            }
        }
        voice.remaining = note.duration + voice.pulse.as_ref().map_or(0, |pulse| pulse.remaining);
        if let Some(noise) = noise {
            let attack = noise.profile.level * velocity * (0.45 + 0.55 * velocity);
            let residual = if voice.noise_remaining == 0 {
                0.0
            } else {
                voice.noise_level
            };
            voice.noise_level = (residual + attack * (0.65 + 0.70 * position)).min(1.5);
            voice.noise_remaining = noise.duration;
        }
    }

    fn choke(&self, voice: &mut Voice) {
        if voice.remaining != 0 && voice.choke.is_none() {
            let mut gain = Ramp::new(1.0);
            gain.set(0.0, self.choke_frames);
            voice.choke = Some(gain);
        }
    }
}

/// A bounded voice pool of damped modal resonators with additive roll strikes.
pub struct PercussionEngine {
    timpani_head: Option<Head>,
    voices: [Voice; VOICES],
    profile: Profile,
    rate: f64,
    notes: [NoteModes; 128],
    articulation: Articulation,
    default_position: f64,
    noise: Option<Noise>,
    sequence: u32,
    fade: u32,
}

impl PercussionEngine {
    pub fn new(rate: u32, model: PercussionModel) -> Option<Self> {
        Self::with_revision(rate, model, ModelRevision::default())
    }

    pub(super) fn with_revision(
        rate: u32,
        model: PercussionModel,
        revision: ModelRevision,
    ) -> Option<Self> {
        if !(44_100..=384_000).contains(&rate) {
            return None;
        }
        let rate_hz = f64::from(rate);
        let mut profile = model.profile();
        let timpani_head = (model == PercussionModel::Timpani
            && revision == ModelRevision::BuiltinV2)
            .then(|| Head::new(rate_hz));
        if timpani_head.is_some() {
            profile.seconds = [0.19, 1.48, 1.08, 0.74, 0.54, 0.44, 0.33, 0.27];
        }
        let decay = |seconds: f64| {
            let frames = (rate_hz * seconds).ceil() as u32;
            // Each mode falls by about 100 dB at its cutoff.
            ((-11.512_925_464_970_229 / f64::from(frames)).exp(), frames)
        };
        let damping = profile.seconds.map(decay);
        let notes = std::array::from_fn(|note| {
            let midi_hz = 440.0 * 2.0_f64.powf((note as f64 - 69.0) / 12.0);
            // Unpitched instruments use bounded tuning around a reference key.
            let frequency = match model {
                PercussionModel::SnareDrum => 175.0 * (midi_hz / 73.416).clamp(0.55, 2.2),
                PercussionModel::BassDrum => 54.0 * (midi_hz / 65.406).clamp(0.55, 2.2),
                PercussionModel::Cymbal => 215.0 * (midi_hz / 138.591).clamp(0.55, 2.2),
                _ => midi_hz,
            };
            let mut result = NoteModes::default();
            for (i, ratio) in profile.ratios.iter().enumerate() {
                let normalized = frequency * ratio / rate_hz;
                if normalized >= 0.45 {
                    break;
                }
                let (radius, duration) = damping[i];
                let (sine, cosine) = (std::f64::consts::TAU * normalized).sin_cos();
                result.modes[i] = Mode {
                    impulse: -profile.gains[i] * sine / radius,
                    rotation: 2.0 * radius * cosine,
                    damping: radius * radius,
                    ..Mode::default()
                };
                result.count += 1;
                result.duration = result.duration.max(duration);
            }
            result
        });
        let noise = profile.noise.map(|profile| {
            let (radius, duration) = decay(profile.seconds);
            let coefficients = profile
                .band
                .map(|hz| 1.0 - (-std::f64::consts::TAU * hz / rate_hz).exp());
            Noise {
                profile,
                coefficients,
                radius,
                // Compensate for the smaller fraction of white-noise energy
                // in a fixed acoustic band as the sample rate rises.
                output_gain: (rate_hz / 48_000.0).sqrt(),
                duration,
            }
        });
        let articulation = Articulation {
            position: if model == PercussionModel::Timpani {
                2.0 / 3.0
            } else {
                0.50
            },
            interval: rate.div_ceil(15),
            roll_enabled: false,
            muted: false,
            choke_frames: (rate * profile.choke_ms).div_ceil(1000),
        };
        Some(Self {
            voices: std::array::from_fn(|_| Voice::default()),
            profile,
            timpani_head,
            rate: rate_hz,
            notes,
            default_position: articulation.position,
            articulation,
            noise,
            sequence: 0,
            fade: rate.div_ceil(200),
        })
    }

    pub fn set_mallet_hardness(&mut self, amount: f64) {
        if (0.0..=1.0).contains(&amount)
            && let Some(head) = &mut self.timpani_head
        {
            head.hardness = amount;
        }
    }

    pub fn set_strike_position(&mut self, amount: f64) {
        if (0.0..=1.0).contains(&amount) {
            self.articulation.position = amount;
        }
    }

    pub fn set_roll_speed(&mut self, amount: f64) {
        if (0.0..=1.0).contains(&amount) {
            self.articulation.interval = (self.rate / (6.0 + 24.0 * amount)).round() as u32;
            for roll in self
                .voices
                .iter_mut()
                .filter_map(|voice| voice.roll.as_mut())
            {
                roll.next = roll.next.min(self.articulation.interval);
            }
        }
    }

    pub fn set_roll(&mut self, enabled: bool) {
        self.articulation.roll_enabled = enabled;
        if !enabled {
            for voice in &mut self.voices {
                voice.roll = None;
            }
        }
    }

    pub fn set_mute(&mut self, muted: bool) {
        if self.articulation.choke_frames == 0 || self.articulation.muted == muted {
            return;
        }
        self.articulation.muted = muted;
        if muted {
            for voice in &mut self.voices {
                self.articulation.choke(voice);
            }
        }
    }

    pub fn reset_controllers(&mut self) {
        self.articulation.position = self.default_position;
        self.set_mallet_hardness(0.5);
        self.set_roll(false);
        self.set_roll_speed(0.375);
        self.set_mute(false);
    }

    pub fn note_on(&mut self, note: u8, velocity: f64) {
        let Some(coefficients) = self.notes.get(usize::from(note)).copied() else {
            return;
        };
        if !(0.0 < velocity && velocity <= 1.0) || coefficients.count == 0 {
            return;
        }
        // Only the latest strike of a note owns its roll. Older strikes ring out.
        self.note_off(note);
        let voice = self
            .voices
            .iter_mut()
            .min_by_key(|voice| (voice.roll.is_some(), voice.remaining))
            .expect("fixed voice pool");
        let last = voice.last + voice.tail.as_ref().map_or(0.0, |tail| tail.value);
        let mut tail = Ramp::new(last);
        tail.set(0.0, self.fade);
        self.sequence = self.sequence.wrapping_add(1);
        *voice = Voice {
            modes: coefficients.modes,
            count: coefficients.count,
            noise_state: (self.sequence.wrapping_mul(0x9e37_79b9) ^ 0x623d_7a51) | 1,
            tail: (last != 0.0).then_some(tail),
            ..Voice::default()
        };
        if self.articulation.choke_frames != 0 && self.articulation.roll_enabled {
            voice.roll = Some(Roll {
                note,
                velocity,
                next: self.articulation.interval,
                alternate: false,
            });
        }
        self.articulation.strike(
            voice,
            &coefficients,
            &self.profile,
            self.noise.as_ref(),
            self.timpani_head.as_ref(),
            self.articulation.position,
            velocity,
        );
        if self.articulation.muted {
            self.articulation.choke(voice);
        }
    }

    pub fn note_off(&mut self, note: u8) {
        for voice in &mut self.voices {
            if voice.roll.as_ref().is_some_and(|roll| roll.note == note) {
                voice.roll = None;
            }
        }
    }

    pub fn active_voice_count(&self) -> usize {
        self.voices
            .iter()
            .filter(|voice| voice.remaining != 0 || voice.roll.is_some())
            .count()
    }

    pub fn reset(&mut self) {
        self.voices = std::array::from_fn(|_| Voice::default());
    }

    pub fn render(&mut self, frames: &mut [StereoFrame]) {
        if self
            .voices
            .iter()
            .all(|voice| voice.remaining == 0 && voice.tail.is_none() && voice.roll.is_none())
        {
            frames.fill([0.0; 2]);
            return;
        }
        for frame in frames {
            let mut sum = 0.0;
            for voice in &mut self.voices {
                if let Some(roll) = &mut voice.roll {
                    roll.next -= 1;
                    if roll.next == 0 {
                        roll.next = self.articulation.interval;
                        roll.alternate = !roll.alternate;
                        let note = usize::from(roll.note);
                        let offset = if roll.alternate { 0.047 } else { -0.036 };
                        let position = (self.articulation.position + offset).clamp(0.0, 1.0);
                        let velocity = roll.velocity * if roll.alternate { 0.52 } else { 0.44 };
                        if voice.remaining == 0 {
                            voice.modes = self.notes[note].modes;
                            voice.noise_remaining = 0;
                        }
                        self.articulation.strike(
                            voice,
                            &self.notes[note],
                            &self.profile,
                            self.noise.as_ref(),
                            self.timpani_head.as_ref(),
                            position,
                            velocity,
                        );
                        if self.articulation.muted {
                            self.articulation.choke(voice);
                        }
                    }
                }
                if let Some(tail) = &mut voice.tail {
                    let value = tail.tick();
                    sum += value;
                    if value == 0.0 {
                        voice.tail = None;
                    }
                }
                if voice.remaining > 0 {
                    voice.remaining -= 1;
                    if let Some(pulse) = &mut voice.pulse {
                        let force = pulse.tick();
                        for (mode, impulse) in
                            voice.modes[..voice.count].iter_mut().zip(pulse.force)
                        {
                            mode.previous += force * impulse;
                        }
                        if pulse.remaining == 0 {
                            voice.pulse = None;
                        }
                    }
                    let modal = voice.modes[..voice.count].iter_mut().map(Mode::tick).sum();
                    let noise = self
                        .noise
                        .as_ref()
                        .map_or(0.0, |noise| noise.sample(voice, modal));
                    let gain = voice.choke.as_mut().map_or(1.0, Ramp::tick);
                    voice.last = (modal + noise) * gain;
                    sum += voice.last;
                    if gain == 0.0 || voice.remaining == 0 {
                        voice.last = 0.0;
                        voice.remaining = 0;
                        voice.pulse = None;
                        voice.choke = None;
                    }
                }
            }
            *frame = [(sum * 0.16) as f32; 2];
        }
    }
}
