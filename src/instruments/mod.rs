//! Hardware-independent synthesis and physical-modeling instruments.

pub(crate) mod analog;
mod percussion;
mod spectral;
mod strings;
pub use strings::StringModel;
mod brass;
mod winds;
mod woodwinds;
pub use percussion::{PercussionEngine, PercussionModel};
pub use winds::{WindEngine, WindModel};

use piano_engine::{design::Unison, engine::Engine};

use crate::audio::StereoFrame;
use crate::midi::{ControlValue, Message, centered};
use crate::sampler::{Bank, Sampler};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum InstrumentKind {
    #[default]
    Basic,
    Piano,
    Spectral,
    Strings,
    Analog,
    Sampler,
    #[serde(untagged)]
    SoloString(StringModel),
    #[serde(untagged)]
    Wind(WindModel),
    #[serde(untagged)]
    Percussion(PercussionModel),
}

impl InstrumentKind {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "basic" => Some(Self::Basic),
            "piano" => Some(Self::Piano),
            "spectral" => Some(Self::Spectral),
            "strings" => Some(Self::Strings),
            "violin" => Some(Self::SoloString(StringModel::Violin)),
            "viola" => Some(Self::SoloString(StringModel::Viola)),
            "cello" => Some(Self::SoloString(StringModel::Cello)),
            "double-bass" | "contrabass" => Some(Self::SoloString(StringModel::DoubleBass)),
            "sampler" => Some(Self::Sampler),
            "analog" => Some(Self::Analog),
            "flute" => Some(Self::Wind(WindModel::Flute)),
            "clarinet" => Some(Self::Wind(WindModel::Clarinet)),
            "oboe" => Some(Self::Wind(WindModel::Oboe)),
            "bassoon" => Some(Self::Wind(WindModel::Bassoon)),
            "trumpet" => Some(Self::Wind(WindModel::Trumpet)),
            "horn" => Some(Self::Wind(WindModel::Horn)),
            "trombone" => Some(Self::Wind(WindModel::Trombone)),
            "tuba" => Some(Self::Wind(WindModel::Tuba)),
            "snare-drum" => Some(Self::Percussion(PercussionModel::SnareDrum)),
            "bass-drum" => Some(Self::Percussion(PercussionModel::BassDrum)),
            "timpani" => Some(Self::Percussion(PercussionModel::Timpani)),
            "xylophone" => Some(Self::Percussion(PercussionModel::Xylophone)),
            "glockenspiel" => Some(Self::Percussion(PercussionModel::Glockenspiel)),
            "cymbal" => Some(Self::Percussion(PercussionModel::Cymbal)),
            _ => None,
        }
    }
}

/// Physical-model revisions. V1 is the original DSP kept for repeatable comparisons.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelRevision {
    BuiltinV1,
    BuiltinV2,
    #[default]
    BuiltinV3,
}

enum EngineState {
    Piano(Box<Engine>),
    Spectral(Box<spectral::SpectralDSP>),
    Strings(Box<strings::StringsDSP>),
    Wind(Box<WindEngine>),
    Percussion(Box<PercussionEngine>),
    Sampler(Box<Sampler>),
}

/// MIDI event handling and stereo rendering for the selected instrument.
pub struct StereoInstrument {
    engine: EngineState,
    held: [u32; 128],
    pizzicato: bool,
    soft_pedal: bool,
}

impl StereoInstrument {
    /// Creates an independent engine, with all render storage prepared here.
    pub fn new(kind: InstrumentKind, rate: u32) -> Option<Self> {
        Self::with_revision(kind, rate, ModelRevision::default())
    }

    pub fn with_revision(kind: InstrumentKind, rate: u32, revision: ModelRevision) -> Option<Self> {
        if !(44_100..=384_000).contains(&rate) {
            return None;
        }
        let rate_hz = f64::from(rate);
        let engine =
            match kind {
                InstrumentKind::Piano => {
                    let mut engine = Engine::with_unison(rate_hz, Unison::Acoustic);
                    engine.gain = 0.013;
                    engine.set_hardness(0.45);
                    engine.room_amount = 0.3;
                    engine.knock = 0.8;
                    engine.body = 0.45;
                    EngineState::Piano(Box::new(engine))
                }
                InstrumentKind::Spectral => {
                    EngineState::Spectral(Box::new(spectral::SpectralDSP::new(rate_hz)))
                }
                InstrumentKind::Strings => EngineState::Strings(Box::new(
                    strings::StringsDSP::new(rate_hz, StringModel::Section, revision),
                )),
                InstrumentKind::SoloString(model) => EngineState::Strings(Box::new(
                    strings::StringsDSP::new(rate_hz, model, revision),
                )),
                InstrumentKind::Wind(model) => {
                    EngineState::Wind(Box::new(WindEngine::with_revision(rate, model, revision)?))
                }
                InstrumentKind::Percussion(model) => EngineState::Percussion(Box::new(
                    PercussionEngine::with_revision(rate, model, revision)?,
                )),
                InstrumentKind::Basic | InstrumentKind::Analog | InstrumentKind::Sampler => {
                    return None;
                }
            };
        Some(Self::with_engine(engine))
    }

    pub fn new_sampler(bank: Arc<Bank>, rate: u32) -> Option<Self> {
        Some(Self::with_engine(EngineState::Sampler(Box::new(
            Sampler::with_bend_limit(bank, rate, 2.0_f64.powf(1.0 / 6.0))?,
        ))))
    }

    fn with_engine(engine: EngineState) -> Self {
        Self {
            engine,
            held: [0; 128],
            pizzicato: false,
            soft_pedal: false,
        }
    }

    pub fn stream_missing_voice_frames(&self) -> Option<u64> {
        match &self.engine {
            EngineState::Sampler(sampler) => sampler.stream_missing_voice_frames(),
            _ => None,
        }
    }

    /// Access the sampler’s native stereo rendering path.
    pub fn sampler_mut(&mut self) -> Option<&mut Sampler> {
        match &mut self.engine {
            EngineState::Sampler(sampler) => Some(sampler),
            _ => None,
        }
    }

    /// Triggers a sampler hit without changing the held MIDI-note state.
    pub fn trigger_sample(&mut self, note: u8, velocity: f64) {
        if let EngineState::Sampler(engine) = &mut self.engine {
            engine.trigger(note, velocity);
        }
    }

    pub fn apply_midi(&mut self, message: Message) {
        match message {
            Message::NoteOn { note, velocity } if velocity <= 127 => {
                self.note_on(note, f64::from(velocity) / 127.0);
            }
            Message::Midi2NoteOn { note, velocity } => {
                self.note_on(note, f64::from(velocity) / 65_535.0);
            }
            Message::NoteOff(note) | Message::Midi2NoteOff { note, .. } => self.note_off(note),
            Message::ControlChange { number, value } if value <= 127 => {
                self.control(number, ControlValue::Midi1(value));
            }
            Message::Midi2ControlChange { number, value } => {
                self.control(number, ControlValue::Midi2(value));
            }
            Message::PitchBend(position) => {
                self.bend(centered(
                    f64::from(i32::from(position.clamp(-8192, 8191)) + 8192),
                    8192.0,
                    16_383.0,
                ));
            }
            Message::Midi2PitchBend(position) => self.bend(ControlValue::Midi2(position).bipolar()),
            Message::PolyPressure { note, value } if note < 128 => {
                if let EngineState::Strings(engine) = &mut self.engine {
                    engine.set_note_pressure(note, value);
                }
            }
            Message::InputReset => {
                self.release();
                self.bend(0.0);
            }
            _ => {}
        }
    }

    pub fn active_voice_count(&self) -> usize {
        match &self.engine {
            EngineState::Piano(engine) => engine.active_voices(),
            EngineState::Spectral(engine) => engine.active_voice_count(),
            EngineState::Strings(engine) => engine.active_voice_count(),
            EngineState::Wind(engine) => engine.active_voice_count(),
            EngineState::Percussion(engine) => engine.active_voice_count(),
            EngineState::Sampler(engine) => engine.active_voice_count(),
        }
    }

    pub fn reset(&mut self) {
        self.held.fill(0);
        match &mut self.engine {
            EngineState::Piano(engine) => engine.all_off(),
            EngineState::Spectral(engine) => engine.reset(),
            EngineState::Strings(engine) => engine.all_off(),
            EngineState::Wind(engine) => engine.reset(),
            EngineState::Percussion(engine) => engine.reset(),
            EngineState::Sampler(engine) => engine.reset(),
        }
    }

    /// Removes room reflections while preserving the instrument's body and direct sound.
    pub fn disable_room(&mut self) {
        match &mut self.engine {
            EngineState::Piano(engine) => engine.room_amount = 0.0,
            EngineState::Strings(engine) => engine.disable_room(),
            _ => {}
        }
    }

    pub fn render(&mut self, frames: &mut [StereoFrame]) {
        match &mut self.engine {
            EngineState::Piano(engine) => {
                for block in frames.chunks_mut(piano_engine::engine::MAX_BLOCK) {
                    engine.process(block.len());
                    for (i, frame) in block.iter_mut().enumerate() {
                        *frame = [engine.out_l[i], engine.out_r[i]];
                    }
                }
            }
            EngineState::Spectral(engine) => engine.render(frames),
            EngineState::Wind(engine) => engine.render(frames),
            EngineState::Percussion(engine) => engine.render(frames),
            EngineState::Sampler(engine) => engine.render(frames),
            EngineState::Strings(engine) => {
                for frame in frames {
                    *frame = engine.render_frame();
                }
            }
        }
    }

    fn note_on(&mut self, note: u8, velocity: f64) {
        if velocity == 0.0 {
            self.note_off(note);
            return;
        }
        let Some(held) = self.held.get_mut(usize::from(note)) else {
            return;
        };
        *held = held.saturating_add(1);
        match &mut self.engine {
            EngineState::Piano(engine) => {
                engine.note_on_with_soft_pedal(usize::from(note), velocity, self.soft_pedal)
            }
            EngineState::Spectral(engine) => {
                engine.note_on(usize::from(note), velocity as f32, self.soft_pedal)
            }
            EngineState::Strings(engine) => {
                engine.note_on(u32::from(note), velocity as f32, self.pizzicato);
            }
            EngineState::Wind(engine) => engine.note_on(note, velocity),
            EngineState::Percussion(engine) => engine.note_on(note, velocity),
            EngineState::Sampler(engine) => engine.note_on(note, velocity),
        }
    }

    fn note_off(&mut self, note: u8) {
        let Some(held) = self
            .held
            .get_mut(usize::from(note))
            .filter(|held| **held != 0)
        else {
            return;
        };
        *held -= 1;
        if *held == 0 {
            self.release_note(usize::from(note));
        }
    }

    fn release_note(&mut self, note: usize) {
        match &mut self.engine {
            EngineState::Piano(engine) => engine.note_off(note),
            EngineState::Spectral(engine) => engine.note_off(note),
            EngineState::Strings(engine) => engine.note_off(note as u32),
            EngineState::Wind(engine) => engine.note_off(note as u8),
            EngineState::Percussion(engine) => engine.note_off(note as u8),
            EngineState::Sampler(engine) => engine.note_off(note as u8),
        }
    }

    fn release(&mut self) {
        self.control(64, ControlValue::Midi1(0));
        self.soft_pedal = false;
        for note in 0..self.held.len() {
            if std::mem::take(&mut self.held[note]) != 0 {
                self.release_note(note);
            }
        }
    }

    fn bend(&mut self, position: f64) {
        let ratio = 2.0_f64.powf(position / 6.0);
        match &mut self.engine {
            EngineState::Piano(_) => {}
            EngineState::Spectral(engine) => engine.set_pitch_ratio(ratio),
            EngineState::Strings(engine) => engine.set_pitch_ratio(ratio),
            EngineState::Wind(engine) => engine.set_pitch_ratio(ratio),
            EngineState::Sampler(engine) => engine.set_pitch_ratio(ratio),
            EngineState::Percussion(_) => {}
        }
    }

    fn control(&mut self, number: u8, value: ControlValue) {
        if number == 121 {
            self.control(64, ControlValue::Midi1(0));
            self.bend(0.0);
            self.soft_pedal = false;
            if let EngineState::Wind(engine) = &mut self.engine {
                engine.set_pressure(0.6);
                engine.set_tone(0.5);
                engine.set_legato(false);
                engine.set_tongue(0.65);
                engine.reset_tube();
                engine.set_lip_tension(0.5);
            }
            if let EngineState::Strings(engine) = &mut self.engine {
                engine.reset_bow();
            }
            if let EngineState::Percussion(engine) = &mut self.engine {
                engine.reset_controllers();
            }
            return;
        }
        match (number, &mut self.engine) {
            (64, EngineState::Piano(engine)) => engine.set_pedal_position(value.unit()),
            (64, EngineState::Spectral(engine)) => engine.sustain(value.unit() as f32),
            (64, EngineState::Strings(engine)) => engine.sustain(value.unit() as f32),
            (64, EngineState::Sampler(engine)) => engine.sustain(value.is_on()),
            (64, EngineState::Wind(engine)) => engine.sustain(value.is_on()),
            (2, EngineState::Wind(engine)) => engine.set_pressure(value.unit()),
            (3, EngineState::Wind(engine)) => engine.set_valve(0, value.is_on()),
            (14, EngineState::Wind(engine)) => engine.set_valve(1, value.is_on()),
            (15, EngineState::Wind(engine)) => engine.set_valve(2, value.is_on()),
            (4, EngineState::Wind(engine)) => engine.set_slide(value.unit()),
            (5, EngineState::Wind(engine)) => engine.set_lip_tension(value.unit()),
            (68, EngineState::Wind(engine)) => engine.set_legato(value.is_on()),
            (73, EngineState::Wind(engine)) => engine.set_tongue(value.unit()),
            (74, EngineState::Wind(engine)) => engine.set_tone(value.unit()),
            (65, EngineState::Percussion(engine)) => engine.set_roll(value.is_on()),
            (69, EngineState::Percussion(engine)) => engine.set_mute(value.is_on()),
            (71, EngineState::Percussion(engine)) => engine.set_roll_speed(value.unit()),
            (4, EngineState::Percussion(engine)) => engine.set_mallet_hardness(value.unit()),
            (75, EngineState::Percussion(engine)) => engine.set_strike_position(value.unit()),
            (67, _) => self.soft_pedal = value.is_on(),
            (1, EngineState::Spectral(engine)) => engine.set_motion(value.unit() as f32),
            (74, EngineState::Spectral(engine)) => engine.set_tilt(value.unit() as f32),
            (1, EngineState::Strings(engine)) => engine.set_expression(value.unit() as f32),
            (2 | 4 | 5, EngineState::Strings(engine)) => engine.set_bow(number, value),
            (68, EngineState::Strings(engine)) => engine.set_legato(value.is_on()),
            (74, EngineState::Strings(engine)) => engine.set_brightness(value.unit() as f32),
            (80, EngineState::Strings(_)) => self.pizzicato = value.is_on(),
            (81, EngineState::Strings(engine)) => engine.set_spiccato(value.is_on()),
            (120, _) => self.reset(),
            (123, _) => self.release(),
            _ => {}
        }
    }
}
