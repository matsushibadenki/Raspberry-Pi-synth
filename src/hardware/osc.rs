//! Immediate OSC performance messages. One datagram contains one MIDI message.
use crate::{
    midi::Message,
    ump::{Decoder, RouteAddress},
};

pub fn decode(packet: &[u8]) -> Option<(RouteAddress, Message)> {
    let mut decoder = Decoder::new(0, 0);
    if let Some(data) = packet.strip_prefix(b"/midi\0\0\0,m\0\0") {
        let [port, status, a, b] = <[u8; 4]>::try_from(data).ok()?;
        if port > 15 || status < 0x80 || a > 127 || b > 127 {
            return None;
        }
        let kind = if status >= 0xf0 { 0x10 } else { 0x20 };
        return decoder.push_routed(u32::from_be_bytes([kind | port, status, a, b]));
    }
    if let Some(data) = packet.strip_prefix(b"/ump\0\0\0\0") {
        let words = if let Some(bytes) = data.strip_prefix(b",i\0\0") {
            <&[u8; 4]>::try_from(bytes).ok()?.as_slice()
        } else {
            <&[u8; 8]>::try_from(data.strip_prefix(b",ii\0")?)
                .ok()?
                .as_slice()
        };
        let mut parts = words.chunks_exact(4);
        let first = u32::from_be_bytes(parts.next()?.try_into().ok()?);
        match (first >> 28, parts.next()) {
            (1 | 2, None) => decoder.push_routed(first),
            (4, Some(second)) => {
                decoder.push_routed(first);
                decoder.push_routed(u32::from_be_bytes(second.try_into().ok()?))
            }
            _ => None,
        }
    } else {
        let (cc, data) = if let Some(data) = packet.strip_prefix(b"/cc\0") {
            (true, data)
        } else {
            (false, packet.strip_prefix(b"/note\0\0\0")?)
        };
        let args: &[u8; 12] = data.strip_prefix(b",iii\0\0\0\0")?.try_into().ok()?;
        let mut ints = args
            .chunks_exact(4)
            .map(|bytes| u32::from_be_bytes(bytes.try_into().unwrap()));
        let channel = u8::try_from(ints.next()?).ok()?.checked_sub(1)?;
        let a = u8::try_from(ints.next()?).ok()?;
        let b = u8::try_from(ints.next()?).ok()?;
        if a > 127 || b > 127 {
            return None;
        }
        Some((
            RouteAddress::new(0, channel)?,
            if cc {
                Message::ControlChange {
                    number: a,
                    value: b,
                }
            } else {
                Message::NoteOn {
                    note: a,
                    velocity: b,
                }
            },
        ))
    }
}
