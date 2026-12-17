//! Discover, select, and connect to ALSA Sequencer MIDI inputs.

use alsa::Direction;
use alsa::seq::{
    Addr, ClientIter, EvCtrl, EvNote, Event, EventType, PortCap, PortIter, PortSubscribe, PortType,
    Seq,
};
use serde::Serialize;

use crate::midi::{Message, Transport};
use crate::ump::RouteAddress;

mod ci;
mod ci_message;
mod ci_property;
pub use ci::discover as discover_ci;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct InputName {
    pub client: String,
    pub port: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct InputPort {
    /// ALSA address for the current device session.
    pub address: String,
    pub name: InputName,
}

fn source_ports(seq: &Seq) -> impl Iterator<Item = (Addr, InputName)> + '_ {
    ClientIter::new(seq).flat_map(move |client| {
        PortIter::new(seq, client.get_client()).filter_map(move |port| {
            if !port
                .get_capability()
                .contains(PortCap::READ | PortCap::SUBS_READ)
            {
                return None;
            }
            let address = Addr {
                client: port.get_client(),
                port: port.get_port(),
            };
            let name = InputName {
                client: client.get_name().ok()?.to_owned(),
                port: port.get_name().ok()?.to_owned(),
            };
            Some((address, name))
        })
    })
}

/// Enumerates Sequencer ports that can send events to a subscriber.
pub fn inputs() -> alsa::Result<Vec<InputPort>> {
    let seq = Seq::open(None, Some(Direction::Capture), true)?;
    Ok(source_ports(&seq)
        .map(|(address, name)| InputPort {
            address: format!("{}:{}", address.client, address.port),
            name,
        })
        .collect())
}

/// A MIDI source selected by its current address or stable name pair.
pub enum InputSelector {
    Address(Addr),
    Named(InputName),
}

impl InputSelector {
    pub fn address(value: &str) -> Option<Self> {
        let (client, port) = value.split_once(':')?;
        Some(Self::Address(Addr {
            client: i32::from(client.parse::<u8>().ok()?),
            port: i32::from(port.parse::<u8>().ok()?),
        }))
    }
}

/// A connected Sequencer subscriber and the two addresses of its subscription.
pub struct Connection {
    pub seq: Seq,
    pub source: Addr,
    pub destination: Addr,
}

/// Opens an input and records its name for reconnects. An ambiguous name waits
/// for a unique match rather than selecting an arbitrary controller.
pub fn connect(selection: &mut InputSelector) -> alsa::Result<Connection> {
    let seq = Seq::open(None, Some(Direction::Capture), true)?;
    seq.set_client_name(c"Raspberry Pi Synth")?;
    let (source, name) = match selection {
        InputSelector::Address(address) => (
            *address,
            InputName {
                client: seq
                    .get_any_client_info(address.client)?
                    .get_name()?
                    .to_owned(),
                port: seq.get_any_port_info(*address)?.get_name()?.to_owned(),
            },
        ),
        InputSelector::Named(name) => {
            let mut matches = source_ports(&seq).filter(|(_, candidate)| candidate == name);
            match (matches.next(), matches.next()) {
                (Some(found), None) => found,
                _ => {
                    return Err(alsa::Error::new(
                        "MIDI device missing or ambiguous",
                        libc::ENODEV,
                    ));
                }
            }
        }
    };
    let port = seq.create_simple_port(
        c"MIDI In",
        PortCap::WRITE | PortCap::SUBS_WRITE,
        PortType::MIDI_GENERIC | PortType::APPLICATION,
    )?;
    let destination = Addr {
        client: seq.client_id()?,
        port,
    };
    let subscription = PortSubscribe::empty()?;
    subscription.set_sender(source);
    subscription.set_dest(destination);
    seq.subscribe_port(&subscription)?;
    *selection = InputSelector::Named(name);
    Ok(Connection {
        seq,
        source,
        destination,
    })
}

/// Decodes performance messages on the selected zero-based MIDI channel.
pub fn decode(event: &Event<'_>, channel: u8) -> Option<Message> {
    let (address, message) = decode_routed(event)?;
    (matches!(message, Message::Transport(_)) || address.channel() == channel).then_some(message)
}

/// MIDI 1.0 uses group zero. Transport is group-wide, just as on UMP input.
pub fn decode_routed(event: &Event<'_>) -> Option<(RouteAddress, Message)> {
    let (channel, message) = match event.get_type() {
        EventType::Clock => (0, Message::Transport(Transport::Clock)),
        EventType::Start => (0, Message::Transport(Transport::Start)),
        EventType::Continue => (0, Message::Transport(Transport::Continue)),
        EventType::Stop => (0, Message::Transport(Transport::Stop)),
        EventType::Songpos => {
            let value = event.get_data::<EvCtrl>()?.value;
            if !(0..=0x3fff).contains(&value) {
                return None;
            }
            (0, Message::Transport(Transport::SongPosition(value as u16)))
        }
        EventType::Controller
        | EventType::Pgmchange
        | EventType::Pitchbend
        | EventType::Chanpress => {
            let control = event.get_data::<EvCtrl>()?;
            let message = match event.get_type() {
                EventType::Controller
                    if control.param <= 127 && (0..=127).contains(&control.value) =>
                {
                    Message::ControlChange {
                        number: control.param as u8,
                        value: control.value as u8,
                    }
                }
                EventType::Pgmchange if (0..=127).contains(&control.value) => {
                    Message::ProgramChange(control.value as u8)
                }
                EventType::Chanpress if (0..=127).contains(&control.value) => {
                    Message::ChannelPressure(control.value as u8)
                }
                EventType::Pitchbend if (-8192..=8191).contains(&control.value) => {
                    Message::PitchBend(control.value as i16)
                }
                _ => return None,
            };
            (control.channel, message)
        }
        EventType::Noteon | EventType::Noteoff | EventType::Keypress => {
            let note = event.get_data::<EvNote>()?;
            if note.note > 127 || note.velocity > 127 {
                return None;
            }
            let message = if event.get_type() == EventType::Keypress {
                Message::PolyPressure {
                    note: note.note,
                    value: crate::midi::ControlValue::Midi1(note.velocity),
                }
            } else if event.get_type() == EventType::Noteon && note.velocity != 0 {
                Message::NoteOn {
                    note: note.note,
                    velocity: note.velocity,
                }
            } else if event.get_type() == EventType::Noteoff {
                Message::Midi1NoteOff {
                    note: note.note,
                    velocity: note.velocity,
                }
            } else {
                Message::NoteOff(note.note)
            };
            (note.channel, message)
        }
        _ => return None,
    };
    Some((RouteAddress::new(0, channel)?, message))
}
