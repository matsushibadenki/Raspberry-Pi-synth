//! MIDI performance messages and sample-positioned processing without a device backend.

use crate::{PolySynth, Waveform};

/// MIDI messages for a single selected channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Message {
    NoteOn {
        note: u8,
        velocity: u8,
    },
    NoteOff(u8),
    ControlChange {
        number: u8,
        value: u8,
    },
    /// Signed wheel position, from -8192 to 8191, with zero at center.
    PitchBend(i16),
    /// Clears held input state and fades voices after input loss.
    InputReset,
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
        let frame = frame.clamp(self.cursor, self.output.len());
        self.synth.render(&mut self.output[self.cursor..frame]);
        self.synth.apply_midi(message);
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
            Message::ControlChange { number, value } => self.control_change(number, value),
            Message::PitchBend(position) => self.pitch_bend(position),
            Message::InputReset => self.release(),
        }
    }

    fn control_change(&mut self, number: u8, value: u8) {
        if value > 127 {
            return;
        }
        match number {
            64 => return self.set_sustain_pedal(value >= 64),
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
        let unit = f32::from(value) / 127.0;
        match number {
            7 => parameters.gain_db = -60.0 + 60.0 * unit,
            70 => {
                parameters.waveform = if value < 64 {
                    Waveform::Sine
                } else {
                    Waveform::Saw
                }
            }
            72 => parameters.release_ms = 5.0 + 1_995.0 * unit,
            73 => parameters.attack_ms = 5.0 + 1_995.0 * unit,
            74 => parameters.cutoff_hz = 20.0 * 1_000.0_f32.powf(unit),
            75 => parameters.decay_ms = 5.0 + 1_995.0 * unit,
            79 => parameters.sustain = unit,
            _ => return,
        }
        self.set_parameters(parameters);
    }
}
