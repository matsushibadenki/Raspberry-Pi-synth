//! Read-only MIDI-CI Property Exchange wire messages and DeviceInfo assembly.

use super::ci_message::{decode, encode};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Resource {
    DeviceInfo,
    ResourceList,
    ChannelList,
    ProgramList(u8),
}

impl Resource {
    fn request_id(self) -> u8 {
        match self {
            Self::DeviceInfo => 1,
            Self::ResourceList => 2,
            Self::ChannelList => 3,
            Self::ProgramList(index) => 4 + index,
        }
    }

    fn header(self) -> &'static [u8] {
        match self {
            Self::DeviceInfo => br#"{"resource":"DeviceInfo"}"#,
            Self::ResourceList => br#"{"resource":"ResourceList"}"#,
            Self::ChannelList => br#"{"resource":"ChannelList"}"#,
            Self::ProgramList(_) => unreachable!("ProgramList requires a resource ID"),
        }
    }
}
const MAX_RESOURCE_BYTES: usize = 64 * 1024;
const MAX_CHUNKS: u16 = 128;

fn query_header(kind: u8, source: u32, target: u32) -> [u8; 14] {
    let mut bytes = [0xf0, 0x7e, 0x7f, 0x0d, kind, 2, 0, 0, 0, 0, 0, 0, 0, 0];
    bytes[6..10].copy_from_slice(&encode(source));
    bytes[10..14].copy_from_slice(&encode(target));
    bytes
}

pub fn capability_inquiry(source: u32, target: u32) -> [u8; 18] {
    let mut bytes = [0; 18];
    bytes[..14].copy_from_slice(&query_header(0x30, source, target));
    bytes[14..].copy_from_slice(&[1, 0, 0, 0xf7]);
    bytes
}

pub fn get(source: u32, target: u32, resource: Resource) -> Vec<u8> {
    get_with_header(source, target, resource, resource.header())
}

pub fn get_programs(source: u32, target: u32, index: u8, id: &str, paginated: bool) -> Vec<u8> {
    // The caller validates IDs as ASCII alphanumeric or underscore.
    let page = if paginated {
        r#","offset":0,"limit":32"#
    } else {
        ""
    };
    let header = format!(r#"{{"resource":"ProgramList","resId":"{id}"{page}}}"#);
    get_with_header(
        source,
        target,
        Resource::ProgramList(index),
        header.as_bytes(),
    )
}

fn get_with_header(source: u32, target: u32, resource: Resource, header: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(24 + header.len());
    bytes.extend_from_slice(&query_header(0x34, source, target));
    bytes.extend_from_slice(&[resource.request_id(), header.len() as u8, 0]);
    bytes.extend_from_slice(header);
    bytes.extend_from_slice(&[1, 0, 1, 0, 0, 0, 0xf7]);
    bytes
}

pub struct Response<'a> {
    pub source: u32,
    pub target: u32,
    pub message: PropertyMessage<'a>,
}

pub enum PropertyMessage<'a> {
    Capabilities(Capabilities),
    Resource(Chunk<'a>),
}

impl<'a> Response<'a> {
    pub fn parse(bytes: &'a [u8]) -> Option<Self> {
        let bytes = bytes.strip_suffix(&[0xf7])?;
        if bytes.len() < 15
            || !bytes.starts_with(&[0xf0, 0x7e, 0x7f, 0x0d])
            || !(1..=15).contains(&bytes[5])
            || bytes[1..].iter().any(|&byte| byte >= 128)
        {
            return None;
        }
        let payload = &bytes[14..];
        let version = bytes[5];
        let message = match bytes[4] {
            0x31 if version == 1 && payload.len() == 1 => {
                PropertyMessage::Capabilities(Capabilities {
                    simultaneous_requests: payload[0],
                    major_version: None,
                    minor_version: None,
                })
            }
            0x31 if version >= 2 && payload.len() >= 3 => {
                PropertyMessage::Capabilities(Capabilities {
                    simultaneous_requests: payload[0],
                    major_version: Some(payload[1]),
                    minor_version: Some(payload[2]),
                })
            }
            0x35 => PropertyMessage::Resource(Chunk::parse(payload)?),
            _ => return None,
        };
        Some(Self {
            source: decode(&bytes[6..10]),
            target: decode(&bytes[10..14]),
            message,
        })
    }
}

#[derive(Serialize)]
pub struct Capabilities {
    pub simultaneous_requests: u8,
    pub major_version: Option<u8>,
    minor_version: Option<u8>,
}

pub struct Chunk<'a> {
    pub resource: Resource,
    header: &'a [u8],
    total: u16,
    number: u16,
    data: &'a [u8],
}

impl<'a> Chunk<'a> {
    fn parse(payload: &'a [u8]) -> Option<Self> {
        let (&request_id, rest) = payload.split_first()?;
        let resource = match request_id {
            1 => Resource::DeviceInfo,
            2 => Resource::ResourceList,
            3 => Resource::ChannelList,
            4..=7 => Resource::ProgramList(request_id - 4),
            _ => return None,
        };
        let (header_len, rest) = rest.split_at_checked(2)?;
        let (header, rest) = rest.split_at_checked(decode(header_len) as usize)?;
        let (counts, data) = rest.split_at_checked(6)?;
        if decode(&counts[4..6]) as usize != data.len() {
            return None;
        }
        Some(Self {
            resource,
            header,
            total: decode(&counts[..2]) as u16,
            number: decode(&counts[2..4]) as u16,
            data,
        })
    }
}

#[derive(Deserialize)]
struct ReplyHeader {
    status: u16,
    #[serde(rename = "totalCount")]
    total_count: Option<u64>,
    #[serde(rename = "mutualEncoding")]
    encoding: Option<String>,
    #[serde(rename = "mediaType")]
    media_type: Option<String>,
}

#[derive(Default)]
pub struct JsonTransfer {
    data: Vec<u8>,
    received: u16,
    total: u16,
    pub response_status: Option<u16>,
    pub total_count: Option<u64>,
}

impl JsonTransfer {
    pub fn started(&self) -> bool {
        self.received != 0
    }

    pub fn receive(&mut self, chunk: Chunk<'_>) -> Result<Option<Value>, &'static str> {
        let Chunk {
            resource,
            header,
            total,
            number,
            data,
        } = chunk;
        if number == 0 {
            return Err("device terminated the chunk transfer");
        }
        if number > MAX_CHUNKS
            || total > MAX_CHUNKS
            || data.len() > MAX_RESOURCE_BYTES - self.data.len()
        {
            return Err("Resource exceeds the size or chunk limit");
        }
        if number != self.received + 1
            || (total != 0 && number > total)
            || (self.received != 0 && self.total != 0 && total != self.total && total != number)
        {
            return Err("invalid resource chunk sequence");
        }
        if number == 1 {
            let header: ReplyHeader =
                serde_json::from_slice(header).map_err(|_| "invalid resource response header")?;
            self.response_status = Some(header.status);
            self.total_count = header.total_count;
            if header.status != 200 {
                return Err("device rejected the resource request");
            }
            if header
                .encoding
                .as_deref()
                .is_some_and(|name| name != "ASCII")
                || header
                    .media_type
                    .as_deref()
                    .is_some_and(|name| name != "application/json")
            {
                return Err("unsupported resource encoding or media type");
            }
        } else if !header.is_empty() {
            return Err("resource header was repeated after the first chunk");
        }
        self.received = number;
        self.total = total;
        self.data.extend_from_slice(data);
        if number != total {
            return Ok(None);
        }
        let info: Value =
            serde_json::from_slice(&self.data).map_err(|_| "invalid resource JSON")?;
        match resource {
            Resource::DeviceInfo if !info.is_object() => {
                return Err("DeviceInfo must be a JSON object");
            }
            Resource::ResourceList | Resource::ChannelList | Resource::ProgramList(_)
                if !info
                    .as_array()
                    .is_some_and(|entries| entries.iter().all(Value::is_object)) =>
            {
                return Err("resource list must be a JSON array of objects");
            }
            _ => {}
        }
        if matches!(resource, Resource::ProgramList(_))
            && !info.as_array().is_some_and(|entries| {
                entries.iter().all(|entry| {
                    entry.get("title").is_some_and(Value::is_string)
                        && entry
                            .get("bankPC")
                            .and_then(Value::as_array)
                            .is_some_and(|address| {
                                address.len() == 3
                                    && address
                                        .iter()
                                        .all(|part| part.as_u64().is_some_and(|value| value <= 127))
                            })
                })
            })
        {
            return Err("ProgramList contains an invalid title or bank/program address");
        }
        Ok(Some(info))
    }
}
