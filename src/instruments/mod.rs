//! Hardware-independent instruments adapted from the standalone DSP engines.

pub(crate) mod analog;
mod spectral;
mod strings;

use piano_engine::{design::Unison, engine::Engine};

use crate::audio::StereoFrame;
use crate::midi::{ControlValue, Message, centered};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InstrumentKind {
    #[default]
    Basic,
    Piano,
    Spectral,
    Strings,
    Analog,
}

impl InstrumentKind {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "basic" => Some(Self::Basic),
            "piano" => Some(Self::Piano),
            "spectral" => Some(Self::Spectral),
            "strings" => Some(Self::Strings),
            "analog" => Some(Self::Analog),
            _ => None,
        }
    }
}

enum EngineState {
    Piano(Box<Engine>),
    Spectral(Box<spectral::SpectralDSP>),
    Strings(Box<strings::StringsDSP>),
}

/// Stereo renderers for physical piano, spectral synthesis, and bowed strings.
pub struct StereoInstrument {
    engine: EngineState,
    held: [u32; 128],
    pizzicato: bool,
    soft_pedal: bool,
}

impl StereoInstrument {
    /// Creates an independent engine, with all render storage prepared here.
    pub fn new(kind: InstrumentKind, rate: u32) -> Option<Self> {
        if !(44_100..=384_000).contains(&rate) {
            return None;
        }
        let rate = f64::from(rate);
        let engine = match kind {
            InstrumentKind::Piano => {
                let mut engine = Engine::with_unison(rate, Unison::Acoustic);
                engine.gain = 0.013;
                engine.set_hardness(0.45);
                engine.room_amount = 0.3;
                engine.knock = 0.8;
                engine.body = 0.45;
                EngineState::Piano(Box::new(engine))
            }
            InstrumentKind::Spectral => {
                EngineState::Spectral(Box::new(spectral::SpectralDSP::new(rate)))
            }
            InstrumentKind::Strings => {
                EngineState::Strings(Box::new(strings::StringsDSP::new(rate)))
            }
            InstrumentKind::Basic | InstrumentKind::Analog => return None,
        };
        Some(Self {
            engine,
            held: [0; 128],
            pizzicato: false,
            soft_pedal: false,
        })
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
        }
    }

    pub fn reset(&mut self) {
        self.held.fill(0);
        match &mut self.engine {
            EngineState::Piano(engine) => engine.all_off(),
            EngineState::Spectral(engine) => engine.reset(),
            EngineState::Strings(engine) => engine.all_off(),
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
        }
    }

    fn control(&mut self, number: u8, value: ControlValue) {
        if number == 121 {
            self.control(64, ControlValue::Midi1(0));
            self.bend(0.0);
            self.soft_pedal = false;
            return;
        }
        match (number, &mut self.engine) {
            (64, EngineState::Piano(engine)) => engine.set_pedal_position(value.unit()),
            (64, EngineState::Spectral(engine)) => engine.sustain(value.unit() as f32),
            (64, EngineState::Strings(engine)) => engine.sustain(value.unit() as f32),
            (67, _) => self.soft_pedal = value.is_on(),
            (1, EngineState::Spectral(engine)) => engine.set_motion(value.unit() as f32),
            (74, EngineState::Spectral(engine)) => engine.set_tilt(value.unit() as f32),
            (1, EngineState::Strings(engine)) => engine.set_expression(value.unit() as f32),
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
