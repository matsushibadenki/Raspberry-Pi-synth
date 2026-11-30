//! MIDI performance messages and sample-positioned processing without a device backend.

use crate::{Parameters, PolySynth, Waveform};

/// MIDI messages for a single selected channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Message {
    NoteOn {
        note: u8,
        velocity: u8,
    },
    NoteOff(u8),
    Midi2NoteOff {
        note: u8,
        velocity: u16,
    },
    Midi2NoteOn {
        note: u8,
        velocity: u16,
    },
    /// Program number in the range 0–127. The host selects the patch.
    ProgramChange(u8),
    /// A MIDI 2.0 Program Change with an optional 14-bit bank.
    Midi2ProgramChange {
        bank: Option<u16>,
        program: u8,
    },
    ControlChange {
        number: u8,
        value: u8,
    },
    Midi2ControlChange {
        number: u8,
        value: u32,
    },
    /// Signed wheel position, from -8192 to 8191, with zero at center.
    PitchBend(i16),
    /// Unsigned MIDI 2.0 wheel position with 0x80000000 at center.
    Midi2PitchBend(u32),
    /// Clears held input state and fades voices after input loss.
    InputReset,
}

/// Raw controller values, kept at the sender's original resolution.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlValue {
    Midi1(u8),
    Midi2(u32),
}

impl ControlValue {
    /// Maps the full controller range to 0–1.
    pub fn unit(self) -> f64 {
        match self {
            Self::Midi1(value) => f64::from(value.min(127)) / 127.0,
            Self::Midi2(value) => f64::from(value) / f64::from(u32::MAX),
        }
    }

    /// Maps hard left, center and hard right exactly to -1, 0 and +1.
    pub fn bipolar(self) -> f64 {
        match self {
            Self::Midi1(value) => centered(f64::from(value.min(127)), 64.0, 127.0),
            Self::Midi2(value) => centered(f64::from(value), 2_147_483_648.0, f64::from(u32::MAX)),
        }
    }

    /// Reads a discrete 7-bit selector from either controller format.
    pub fn selector(self) -> u8 {
        match self {
            Self::Midi1(value) => value.min(127),
            Self::Midi2(value) => (value >> 25) as u8,
        }
    }

    pub fn is_on(self) -> bool {
        match self {
            Self::Midi1(value) => value >= 64,
            Self::Midi2(value) => value >= 0x8000_0000,
        }
    }
}

pub(crate) fn centered(value: f64, center: f64, maximum: f64) -> f64 {
    let offset = value - center;
    offset
        / if offset < 0.0 {
            center
        } else {
            maximum - center
        }
}

/// A mono output block that can receive events at sample offsets.
///
/// Events arriving late or out of order apply at the current cursor.
/// Call `finish` to render any remaining samples.
pub struct Block<'a> {
    synth: &'a mut PolySynth,
    output: &'a mut [f32],
    cursor: usize,
}

impl<'a> Block<'a> {
    pub fn new(synth: &'a mut PolySynth, output: &'a mut [f32]) -> Self {
        Self {
            synth,
            output,
            cursor: 0,
        }
    }

    /// Applies an event at a frame within the block, or at its end if out of range.
    pub fn apply_at(&mut self, frame: usize, message: Message) {
        self.advance_to(frame);
        self.synth.apply_midi(message);
    }

    /// Sets a host-selected patch at the given frame while retaining voices.
    pub fn set_parameters_at(&mut self, frame: usize, parameters: Parameters) -> bool {
        self.advance_to(frame);
        self.synth.set_parameters(parameters)
    }

    fn advance_to(&mut self, frame: usize) {
        let frame = frame.clamp(self.cursor, self.output.len());
        self.synth.render(&mut self.output[self.cursor..frame]);
        self.cursor = frame;
    }

    pub fn position(&self) -> usize {
        self.cursor
    }

    pub fn finish(self) {
        self.synth.render(&mut self.output[self.cursor..]);
    }
}

impl PolySynth {
    /// Applies a normalised message from a MIDI input or an offline sequencer.
    pub fn apply_midi(&mut self, message: Message) {
        match message {
            Message::NoteOn { note, velocity } => self.note_on(note, velocity),
            Message::NoteOff(note) => self.note_off(note),
            Message::Midi2NoteOn { note, velocity } => self.note_on_16(note, velocity),
            // Release timing is defined by the patch rather than release velocity.
            Message::Midi2NoteOff { note, .. } => self.note_off(note),
            Message::ProgramChange(_) | Message::Midi2ProgramChange { .. } => {}
            Message::ControlChange { number, value } if value <= 127 => {
                self.control_change(number, ControlValue::Midi1(value));
            }
            Message::ControlChange { .. } => {}
            Message::Midi2ControlChange { number, value } => {
                self.control_change(number, ControlValue::Midi2(value));
            }
            Message::PitchBend(position) => self.pitch_bend(position),
            Message::Midi2PitchBend(position) => self.pitch_bend_32(position),
            Message::InputReset => self.release(),
        }
    }

    fn control_change(&mut self, number: u8, value: ControlValue) {
        match number {
            64 => return self.set_sustain_pedal(value.is_on()),
            120 => return self.all_sound_off(),
            121 => {
                self.set_sustain_pedal(false);
                self.pitch_bend(0);
                return;
            }
            123 => return self.all_notes_off(),
            _ => {}
        }
        let mut parameters = self.parameters();
        let unit = value.unit();
        match number {
            7 => parameters.gain_db = -60.0 + 60.0 * unit,
            70 => {
                parameters.waveform = if !value.is_on() {
                    Waveform::Sine
                } else {
                    Waveform::Saw
                }
            }
            72 => parameters.release_ms = 5.0 + 1_995.0 * unit,
            73 => parameters.attack_ms = 5.0 + 1_995.0 * unit,
            74 => parameters.cutoff_hz = 20.0 * 1_000.0_f64.powf(unit),
            75 => parameters.decay_ms = 5.0 + 1_995.0 * unit,
            79 => parameters.sustain = unit,
            _ => return,
        }
        self.set_parameters(parameters);
    }
}
