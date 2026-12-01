//! MIDI-CI Discovery and Profile Inquiry SysEx messages.

use serde::Serialize;

pub const MAX_SYSEX_BYTES: usize = 16_384;
pub const MUID_LIMIT: u32 = 0x0fff_ff00;

const BROADCAST: u32 = 0x0fff_ffff;
const DISCOVERY: [u8; 5] = [0xf0, 0x7e, 0x7f, 0x0d, 0x70];
const REPLY: [u8; 5] = [0xf0, 0x7e, 0x7f, 0x0d, 0x71];

pub fn inquiry(muid: u32, path: u8) -> [u8; 32] {
    let mut message = [0; 32];
    message[..5].copy_from_slice(&DISCOVERY);
    message[5] = 2;
    message[6..10].copy_from_slice(&encode(muid));
    message[10..14].copy_from_slice(&encode(BROADCAST));
    // 0x7D is the non-commercial SysEx manufacturer ID.
    message[14] = 0x7d;
    message[26..30].copy_from_slice(&encode(MAX_SYSEX_BYTES as u32));
    message[30] = path;
    message[31] = 0xf7;
    message
}

#[derive(Serialize)]
pub struct Capabilities {
    bitmap: u8,
    protocol_negotiation: bool,
    profile_configuration: bool,
    property_exchange: bool,
    process_inquiry: bool,
}

#[derive(Serialize)]
pub struct Reply {
    pub muid: u32,
    message_format: u8,
    manufacturer: [u8; 3],
    device_family: u16,
    device_model: u16,
    software_revision: [u8; 4],
    capabilities: Capabilities,
    max_sysex_bytes: u32,
    pub output_path_id: Option<u8>,
    pub function_block: Option<u8>,
}

impl Reply {
    pub fn supports_property_exchange(&self) -> bool {
        self.capabilities.property_exchange
    }

    pub fn supports_profiles(&self) -> bool {
        self.capabilities.profile_configuration
    }

    pub fn parse(bytes: &[u8]) -> Option<(u32, Self)> {
        if bytes.len() < 31
            || !bytes.starts_with(&REPLY)
            || bytes.last() != Some(&0xf7)
            || bytes[1..bytes.len() - 1].iter().any(|&byte| byte >= 128)
        {
            return None;
        }
        let version = bytes[5];
        if version == 0 || version > 0x0f || (version >= 2 && bytes.len() < 33) {
            return None;
        }
        let muid = decode(&bytes[6..10]);
        if muid >= MUID_LIMIT {
            return None;
        }
        let target = decode(&bytes[10..14]);
        let flags = bytes[25];
        Some((
            target,
            Self {
                muid,
                message_format: version,
                manufacturer: bytes[14..17].try_into().ok()?,
                device_family: decode(&bytes[17..19]) as u16,
                device_model: decode(&bytes[19..21]) as u16,
                software_revision: bytes[21..25].try_into().ok()?,
                capabilities: Capabilities {
                    bitmap: flags,
                    protocol_negotiation: flags & 2 != 0,
                    profile_configuration: flags & 4 != 0,
                    property_exchange: flags & 8 != 0,
                    process_inquiry: flags & 16 != 0,
                },
                max_sysex_bytes: decode(&bytes[26..30]),
                output_path_id: (version >= 2).then(|| bytes[30]),
                function_block: (version >= 2)
                    .then(|| bytes[31])
                    .filter(|&block| block != 0x7f),
            },
        ))
    }
}

pub fn profile_inquiry(source: u32, target: u32) -> [u8; 15] {
    let mut message = [
        0xf0, 0x7e, 0x7f, 0x0d, 0x20, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0xf7,
    ];
    message[6..10].copy_from_slice(&encode(source));
    message[10..14].copy_from_slice(&encode(target));
    message
}

#[derive(Serialize)]
pub struct ProfileReply {
    pub device_id: u8,
    scope: &'static str,
    channel: Option<u8>,
    enabled: Vec<[u8; 5]>,
    disabled: Vec<[u8; 5]>,
}

impl ProfileReply {
    pub fn parse(bytes: &[u8]) -> Option<(u32, u32, Self)> {
        if bytes.len() < 19
            || bytes[..2] != [0xf0, 0x7e]
            || bytes[3..5] != [0x0d, 0x21]
            || !(1..=0x0f).contains(&bytes[5])
            || bytes.last() != Some(&0xf7)
            || bytes[1..bytes.len() - 1].iter().any(|&byte| byte >= 128)
        {
            return None;
        }
        let device_id = bytes[2];
        let (scope, channel) = match device_id {
            0..=15 => ("channel", Some(device_id + 1)),
            0x7e => ("group", None),
            0x7f => ("function_block", None),
            _ => return None,
        };
        let source = decode(&bytes[6..10]);
        let target = decode(&bytes[10..14]);
        let (enabled, rest) = profile_ids(&bytes[14..bytes.len() - 1])?;
        let (disabled, trailing) = profile_ids(rest)?;
        if bytes[5] <= 2 && !trailing.is_empty() {
            return None;
        }
        Some((
            source,
            target,
            Self {
                device_id,
                scope,
                channel,
                enabled,
                disabled,
            },
        ))
    }

    pub fn is_final(&self) -> bool {
        self.device_id == 0x7f
    }
}

fn profile_ids(bytes: &[u8]) -> Option<(Vec<[u8; 5]>, &[u8])> {
    let (count, rest) = bytes.split_at_checked(2)?;
    let (ids, remaining) = rest.split_at_checked(decode(count) as usize * 5)?;
    Some((ids.as_chunks::<5>().0.to_vec(), remaining))
}

pub(super) fn encode(value: u32) -> [u8; 4] {
    std::array::from_fn(|index| ((value >> (index * 7)) & 0x7f) as u8)
}

pub(super) fn decode(bytes: &[u8]) -> u32 {
    bytes
        .iter()
        .enumerate()
        .map(|(index, &byte)| u32::from(byte) << (index * 7))
        .sum()
}
