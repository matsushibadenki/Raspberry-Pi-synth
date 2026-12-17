//! Fixed-storage UMP framing and channel voice decoding.

use crate::midi::{Message, Transport};

/// Word counts for every four-bit UMP message type, including reserved types.
const PACKET_WORDS: [usize; 16] = [1, 1, 1, 2, 2, 4, 1, 1, 2, 2, 2, 3, 3, 4, 4, 4];

/// A zero-based UMP group and channel address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RouteAddress {
    group: u8,
    channel: u8,
}

impl RouteAddress {
    pub const COUNT: usize = 16 * 16;
    pub const DEFAULT: Self = Self {
        group: 0,
        channel: 0,
    };

    pub fn new(group: u8, channel: u8) -> Option<Self> {
        (group < 16 && channel < 16).then_some(Self { group, channel })
    }

    pub fn group(self) -> u8 {
        self.group
    }
    pub fn channel(self) -> u8 {
        self.channel
    }

    pub fn index(self) -> usize {
        usize::from(self.group) * 16 + usize::from(self.channel)
    }
}

/// Decodes packets for one zero-based UMP group and MIDI channel.
/// Pass each native-endian word in arrival order, including across read boundaries.
pub struct Decoder {
    group: u8,
    channel: u8,
    packet: [u32; 4],
    received: usize,
    expected: usize,
}

impl Decoder {
    pub fn new(group: u8, channel: u8) -> Self {
        Self {
            group,
            channel,
            packet: [0; 4],
            received: 0,
            expected: 0,
        }
    }

    pub fn push(&mut self, word: u32) -> Option<Message> {
        let (address, message) = self.push_routed(word)?;
        (address.group == self.group
            && (address.channel == self.channel || matches!(message, Message::Transport(_))))
        .then_some(message)
    }

    /// Returns a complete routed message. System transport uses channel zero
    /// as a placeholder and applies to the entire UMP group.
    pub fn push_routed(&mut self, word: u32) -> Option<(RouteAddress, Message)> {
        if self.received == 0 {
            self.expected = PACKET_WORDS[(word >> 28) as usize];
        }
        self.packet[self.received] = word;
        self.received += 1;
        if self.received != self.expected {
            return None;
        }
        self.received = 0;
        self.decode()
    }

    fn decode(&self) -> Option<(RouteAddress, Message)> {
        let [header, data1, first, second] = self.packet[0].to_be_bytes();
        if header >> 4 == 0x1 {
            let transport = Transport::decode(data1, first, second)?;
            return Some((
                RouteAddress {
                    group: header & 0x0f,
                    channel: 0,
                },
                Message::Transport(transport),
            ));
        }
        let status = data1 >> 4;
        let message = match header >> 4 {
            0x2 => decode_midi1(status, first, second),
            0x4 => decode_midi2(status, first, second, self.packet[1]),
            _ => None,
        }?;
        Some((
            RouteAddress {
                group: header & 0x0f,
                channel: data1 & 0x0f,
            },
            message,
        ))
    }
}

fn decode_midi1(status: u8, first: u8, second: u8) -> Option<Message> {
    if first > 127 || second > 127 {
        return None;
    }
    match status {
        0x8 => Some(Message::Midi1NoteOff {
            note: first,
            velocity: second,
        }),
        0x9 if second == 0 => Some(Message::NoteOff(first)),
        0x9 => Some(Message::NoteOn {
            note: first,
            velocity: second,
        }),
        0xa => Some(Message::PolyPressure {
            note: first,
            value: crate::midi::ControlValue::Midi1(second),
        }),
        0xb => Some(Message::ControlChange {
            number: first,
            value: second,
        }),
        0xc => Some(Message::ProgramChange(first)),
        0xd => Some(Message::ChannelPressure(first)),
        0xe => Some(Message::PitchBend(
            ((i16::from(second) << 7) | i16::from(first)) - 8192,
        )),
        _ => None,
    }
}

fn decode_midi2(status: u8, first: u8, options: u8, word: u32) -> Option<Message> {
    match status {
        0x8 if first <= 127 => Some(Message::Midi2NoteOff {
            note: first,
            velocity: (word >> 16) as u16,
        }),
        0x9 if first <= 127 => Some(Message::Midi2NoteOn {
            note: first,
            // A MIDI 2.0 Note On with velocity zero remains a Note On.
            velocity: (word >> 16) as u16,
        }),
        // MIDI 2.0 selects banks in Program Change, not in separate controllers.
        0xb if first <= 127 && !matches!(first, 0 | 32) => Some(Message::Midi2ControlChange {
            number: first,
            value: word,
        }),
        0xc => {
            let [program, _, msb, lsb] = word.to_be_bytes();
            if program > 127 {
                return None;
            }
            let bank = if options & 1 == 0 {
                None
            } else if msb <= 127 && lsb <= 127 {
                Some((u16::from(msb) << 7) | u16::from(lsb))
            } else {
                return None;
            };
            Some(Message::Midi2ProgramChange { bank, program })
        }
        0xa if first <= 127 => Some(Message::PolyPressure {
            note: first,
            value: crate::midi::ControlValue::Midi2(word),
        }),
        0xd => Some(Message::Midi2ChannelPressure(word)),
        0xe => Some(Message::Midi2PitchBend(word)),
        _ => None,
    }
}
