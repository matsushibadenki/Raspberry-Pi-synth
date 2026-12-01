//! ALSA control metadata for the device inventory. Never opens raw UMP streams.

use std::fs::{self, File};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::FileTypeExt;
use std::path::{Path, PathBuf};

use serde::Serialize;

// Packed Linux UAPI layouts from <sound/asound.h>.
#[repr(C, packed)]
struct EndpointInfo {
    card: i32,
    device: i32,
    flags: u32,
    protocol_caps: u32,
    protocol: u32,
    num_blocks: u32,
    version: u16,
    family_id: u16,
    model_id: u16,
    manufacturer_id: u32,
    sw_revision: [u8; 4],
    padding: u16,
    name: [u8; 128],
    product_id: [u8; 128],
    reserved: [u8; 32],
}

#[repr(C, packed)]
struct BlockInfo {
    card: i32,
    device: i32,
    block_id: u8,
    direction: u8,
    active: u8,
    first_group: u8,
    num_groups: u8,
    midi_ci_version: u8,
    sysex8_streams: u8,
    ui_hint: u8,
    flags: u32,
    name: [u8; 128],
    reserved: [u8; 32],
}

const _: () = {
    assert!(size_of::<EndpointInfo>() == 328);
    assert!(size_of::<BlockInfo>() == 180);
};

nix::ioctl_readwrite!(endpoint_info, b'U', 0x44, EndpointInfo);
nix::ioctl_readwrite!(block_info, b'U', 0x45, BlockInfo);

const PROTOCOLS: [(u32, &str); 2] = [(0x0100, "MIDI 1.0"), (0x0200, "MIDI 2.0")];
const GROUP_COUNT: u8 = 16;
const MAX_BLOCKS: u32 = 32;

#[derive(Serialize)]
pub struct Endpoint {
    path: PathBuf,
    card: i32,
    device: i32,
    #[serde(flatten)]
    metadata: Option<EndpointMetadata>,
    error: Option<String>,
}

#[derive(Serialize)]
struct EndpointMetadata {
    name: String,
    product_id: String,
    supported_protocols: Vec<&'static str>,
    current_protocol: Option<&'static str>,
    available_groups: Option<Vec<u8>>,
    function_blocks: Vec<FunctionBlock>,
    function_block_errors: Vec<String>,
}

#[derive(Serialize)]
struct FunctionBlock {
    id: u8,
    name: String,
    direction: &'static str,
    active: bool,
    midi1_only: bool,
    midi_ci_version: Option<u8>,
    groups: Option<Vec<u8>>,
}

pub fn endpoints() -> io::Result<Vec<Endpoint>> {
    let entries = match fs::read_dir("/dev/snd") {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut endpoints = Vec::new();
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let Some((card, device)) = name.to_str().and_then(endpoint_address) else {
            continue;
        };
        match entry.file_type() {
            Ok(kind) if kind.is_char_device() => {}
            Ok(_) => continue,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        }
        let path = entry.path();
        let (metadata, error) = match query(&path, card, device) {
            Ok(metadata) => (Some(metadata), None),
            Err(error) => (None, Some(error.to_string())),
        };
        endpoints.push(Endpoint {
            path,
            card,
            device,
            metadata,
            error,
        });
    }
    endpoints.sort_unstable_by_key(|endpoint| (endpoint.card, endpoint.device));
    Ok(endpoints)
}

fn endpoint_address(name: &str) -> Option<(i32, i32)> {
    let (card, device) = name.strip_prefix("umpC")?.split_once('D')?;
    let card = i32::try_from(card.parse::<u32>().ok()?).ok()?;
    let device = i32::try_from(device.parse::<u32>().ok()?).ok()?;
    Some((card, device))
}

fn query(path: &Path, card: i32, device: i32) -> io::Result<EndpointMetadata> {
    let control = File::open(path.with_file_name(format!("controlC{card}")))?;
    // SAFETY: The UAPI structs contain only integers and byte arrays. Zero is
    // valid for every field, including reserved fields that must start at zero.
    let mut info: EndpointInfo = unsafe { std::mem::zeroed() };
    info.device = device;
    // SAFETY: The live control fd and writable packed UAPI buffer are valid
    // for this synchronous ioctl.
    unsafe { endpoint_info(control.as_raw_fd(), &mut info) }?;

    let mut function_blocks = Vec::new();
    let mut function_block_errors = Vec::new();
    if info.num_blocks > MAX_BLOCKS {
        function_block_errors.push("Invalid Function Block count".into());
    }
    // ALSA can report the highest block ID plus one for sparse endpoints.
    // ENOENT denotes an unpopulated ID.
    for id in 0..info.num_blocks.min(MAX_BLOCKS) as u8 {
        match query_block(&control, device, id) {
            Ok(block) => function_blocks.push(block),
            Err(nix::errno::Errno::ENOENT) => {}
            Err(error) => function_block_errors.push(format!("Function Block {id}: {error}")),
        }
    }

    let complete = !function_blocks.is_empty() && function_block_errors.is_empty();
    let available_groups = if complete && function_blocks.iter().all(|block| block.groups.is_some())
    {
        Some(
            (0..GROUP_COUNT)
                .filter(|group| {
                    function_blocks.iter().any(|block| {
                        block.active
                            && block
                                .groups
                                .as_ref()
                                .is_some_and(|groups| groups.contains(group))
                    })
                })
                .collect(),
        )
    } else {
        None
    };

    Ok(EndpointMetadata {
        name: string(&info.name),
        product_id: string(&info.product_id),
        supported_protocols: PROTOCOLS
            .into_iter()
            .filter_map(|(bit, name)| (info.protocol_caps & bit != 0).then_some(name))
            .collect(),
        current_protocol: PROTOCOLS
            .into_iter()
            .find_map(|(bit, name)| (info.protocol & 0x0300 == bit).then_some(name)),
        available_groups,
        function_blocks,
        function_block_errors,
    })
}

fn query_block(control: &File, device: i32, id: u8) -> nix::Result<FunctionBlock> {
    // SAFETY: All fields are integers or byte arrays and accept zero.
    let mut info: BlockInfo = unsafe { std::mem::zeroed() };
    info.device = device;
    info.block_id = id;
    // SAFETY: The live control fd and writable packed UAPI buffer are valid
    // for this synchronous ioctl.
    unsafe { block_info(control.as_raw_fd(), &mut info) }?;
    let groups = info
        .first_group
        .checked_add(info.num_groups)
        .filter(|&end| end <= GROUP_COUNT)
        .map(|end| (info.first_group..end).collect());
    Ok(FunctionBlock {
        id,
        name: string(&info.name),
        direction: match info.direction {
            1 => "input",
            2 => "output",
            3 => "bidirectional",
            _ => "unknown",
        },
        active: info.active != 0,
        midi1_only: info.flags & 0x03 != 0,
        midi_ci_version: (info.midi_ci_version != 0).then_some(info.midi_ci_version),
        groups,
    })
}

fn string(bytes: &[u8]) -> String {
    let end = bytes
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}
