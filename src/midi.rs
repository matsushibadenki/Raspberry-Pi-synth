//! MIDI performance messages and sample-positioned processing without a device backend.

use crate::{FilterMode, FilterSlope, Parameters, PolySynth, Waveform};

/// Channel-independent MIDI clock and transport messages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transport {
    Clock,
    Start,
    Continue,
    Stop,
    SongPosition(u16),
}

impl Transport {
    pub(crate) fn decode(status: u8, low: u8, high: u8) -> Option<Self> {
        match status {
            0xf2 if low < 128 && high < 128 => {
                Some(Self::SongPosition(u16::from(high) << 7 | u16::from(low)))
            }
            0xf8 => Some(Self::Clock),
            0xfa => Some(Self::Start),
            0xfb => Some(Self::Continue),
            0xfc => Some(Self::Stop),
            _ => None,
        }
    }
}

/// MIDI 1.0 MPE zones. Channels are zero-based at the protocol boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum MpeZone {
    Lower,
    Upper,
}

impl MpeZone {
    pub fn manager_channel(self) -> u8 {
        match self {
            Self::Lower => 0,
            Self::Upper => 15,
        }
    }

    /// Members are numbered 1–15 outwards from their own manager.
    pub fn member_number(self, channel: u8) -> u8 {
        self.manager_channel().abs_diff(channel)
    }

    pub fn member_channel(self, number: u8) -> u8 {
        self.manager_channel().abs_diff(number)
    }

    pub fn other(self) -> Self {
        match self {
            Self::Lower => Self::Upper,
            Self::Upper => Self::Lower,
        }
    }
}

/// A member's MIDI 1.0 performance controls at a musical position.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct MemberExpression {
    pub bend: i16,
    pub bend_range: u8,
    pub timbre: u8,
    pub pressure: u8,
}

impl Default for MemberExpression {
    fn default() -> Self {
        Self {
            bend: 0,
            bend_range: 48,
            timbre: 64,
            pressure: 0,
        }
    }
}

impl MemberExpression {
    pub fn is_valid(self) -> bool {
        (-8192..=8191).contains(&self.bend)
            && self.bend_range <= 96
            && self.timbre <= 127
            && self.pressure <= 127
    }
}

/// Channel voice messages used for MIDI 1.0 MPE member expression.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemberEvent {
    NoteOn { note: u8, velocity: u8 },
    NoteOff(u8),
    Bend(i16),
    Timbre(u8),
    Pressure(u8),
    RegisteredControl { number: u8, value: u8 },
    ResetControllers,
    AllNotesOff,
    AllSoundOff,
}

impl MemberEvent {
    pub fn from_midi(message: Message) -> Option<Self> {
        Some(match message {
            Message::NoteOn { note, velocity: 0 }
            | Message::NoteOff(note)
            | Message::Midi1NoteOff { note, .. } => Self::NoteOff(note),
            Message::NoteOn { note, velocity } => Self::NoteOn { note, velocity },
            Message::PitchBend(value) => Self::Bend(value),
            Message::ControlChange { number: 74, value } => Self::Timbre(value),
            Message::ChannelPressure(value) => Self::Pressure(value),
            Message::ControlChange {
                number: number @ (6 | 98..=101),
                value,
            } => Self::RegisteredControl { number, value },
            Message::ControlChange { number: 121, .. } => Self::ResetControllers,
            Message::ControlChange { number: 120, .. } => Self::AllSoundOff,
            Message::ControlChange { number: 123, .. } => Self::AllNotesOff,
            _ => return None,
        })
    }
}

/// MIDI messages from a selected channel or its associated transport.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Message {
    NoteOn {
        note: u8,
        velocity: u8,
    },
    NoteOff(u8),
    Midi1NoteOff {
        note: u8,
        velocity: u8,
    },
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
    ChannelPressure(u8),
    MpeMember {
        /// Physical MIDI channel, zero-based, in the receiving synth’s zone.
        channel: u8,
        event: MemberEvent,
    },
    /// Unsigned MIDI 2.0 wheel position with 0x80000000 at center.
    Midi2PitchBend(u32),
    PolyPressure {
        note: u8,
        value: ControlValue,
    },
    Midi2ChannelPressure(u32),
    /// Clears held input state and fades voices after input loss.
    InputReset,
    Transport(Transport),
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
            Message::Midi1NoteOff { note, .. } | Message::Midi2NoteOff { note, .. } => {
                self.note_off(note)
            }
            Message::ProgramChange(_) | Message::Midi2ProgramChange { .. } => {}
            Message::ControlChange {
                number: number @ (6 | 98..=101),
                value,
            } if value <= 127 => {
                self.manager_control(number, value);
            }
            Message::ControlChange { number, value } if value <= 127 => {
                self.control_change(number, ControlValue::Midi1(value));
            }
            Message::ControlChange { .. } => {}
            Message::Midi2ControlChange { number, value } => {
                self.control_change(number, ControlValue::Midi2(value));
            }
            Message::PitchBend(position) => self.pitch_bend(position),
            Message::Midi2PitchBend(position) => self.pitch_bend_32(position),
            Message::PolyPressure { note, value } => self.pressure(Some(note), value.unit()),
            Message::Midi2ChannelPressure(value) => {
                self.pressure(None, ControlValue::Midi2(value).unit())
            }
            Message::InputReset => self.release(),
            Message::MpeMember { channel, event } => self.apply_member(channel, event),
            Message::ChannelPressure(_) | Message::Transport(_) => {}
        }
    }

    fn control_change(&mut self, number: u8, value: ControlValue) {
        match number {
            64 => return self.set_sustain_pedal(value.is_on()),
            120 => return self.all_sound_off(),
            121 => {
                self.pressure(None, 0.0);
                self.set_sustain_pedal(false);
                self.pitch_bend(0);
                self.reset_member_controllers();
                return;
            }
            123 => return self.all_notes_off(),
            _ => {}
        }
        let mut parameters = self.parameters();
        let unit = value.unit();
        match number {
            3 if self.uses_ladder() => parameters.filter_drive_db = 24.0 * unit,
            12 if self.uses_ladder() => {
                parameters.filter_slope = if value.is_on() {
                    FilterSlope::Db24
                } else {
                    FilterSlope::Db12
                };
            }
            13 if self.uses_ladder() => {
                parameters.filter_mode = match value.selector() {
                    0..=42 => FilterMode::LowPass,
                    43..=84 => FilterMode::HighPass,
                    _ => FilterMode::BandPass,
                };
            }
            14 if self.uses_ladder() => parameters.modulation.cross_fm_depth = 2.0 * unit,
            15 if self.uses_ladder() => {
                parameters.modulation.oscillator_b_semitones = 24.0 * value.bipolar();
            }
            48 if self.uses_ladder() => {
                parameters.modulation.envelope_pitch_semitones = 24.0 * value.bipolar();
            }
            49 if self.uses_ladder() => {
                parameters.modulation.envelope_cutoff_octaves = 8.0 * value.bipolar();
            }
            50 if self.uses_ladder() => {
                parameters.modulation.oscillator_cutoff_octaves = 4.0 * value.bipolar();
            }
            71 if self.uses_ladder() => parameters.filter_resonance = unit,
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
