use std::io;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::time::{Duration, Instant};

use raspberry_pi_synth::ump::RouteAddress;
use raspberry_pi_synth::{
    Parameters,
    effects::{EffectEdit, EffectGraph, EffectStatus, ImportOptions, MAX_EFFECT_IMPORT_BYTES},
    instruments::InstrumentKind,
    preset::{OutputParameters, ProgramAddress},
    rhythm::PlaybackStatus,
};
use rtrb::{Consumer, Producer, PushError, RingBuffer};
use serde::{Deserialize, Serialize};
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};

use crate::effect_reload::{
    ImportResult, ProgramCatalog, ProgramQuery, ProgramSort, ProgramTransfer, RenameResult,
    SortOrder,
};

const PORT: u16 = 8765;
const SNAPSHOT_PATH: &str = "/api/v1/snapshot";
const UPDATE_INTERVAL: Duration = Duration::from_secs(1);
const STALE_AFTER: Duration = Duration::from_secs(3);

const EFFECT_ARCHIVE_PATH: &str = "/api/v1/effects/programs/archive";
const EFFECT_PROGRAMS_PATH: &str = "/api/v1/effects/programs";
const EFFECTS_PATH: &str = "/api/v1/effects";
const MAX_EFFECT_BODY: usize = 1_024;
const COMMAND_TIMEOUT: Duration = Duration::from_millis(150);
const WRITE_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Clone, Copy)]
pub enum EffectAction {
    Recall(ProgramAddress),
    Save(ProgramAddress),
    Delete(ProgramAddress),
    Transfer(ProgramTransfer),
    Edit(EffectEdit),
}

#[derive(Clone, Copy)]
struct Command {
    id: u64,
    deadline: Instant,
    route: RouteAddress,
    action: EffectAction,
}

#[derive(Clone, Copy)]
pub enum CommandResult {
    Applied,
    Saved,
    Deleted,
    Copied,
    Moved,
    TransferBusy,
    TransferConflict,
    TransferFailed,
    TransferSuperseded,
    DeleteBusy,
    DeleteFailed,
    DeleteSuperseded,
    SaveBusy,
    SaveFailed,
    SaveSuperseded,
    RouteMissing,
    GraphMissing,
    ProgramMissing,
    NodeMissing,
    InvalidParameter,
    Expired,
}

struct Reply(u64, CommandResult);

pub struct EffectCommands {
    commands: Consumer<Command>,
    replies: Producer<Reply>,
}

impl EffectCommands {
    /// Services at most one command at the start of a PCM block.
    pub fn service(
        &mut self,
        apply: impl FnOnce(u64, RouteAddress, EffectAction) -> Option<CommandResult>,
    ) {
        if self.replies.is_full() {
            return;
        }
        if let Ok(command) = self.commands.pop() {
            let result = if Instant::now() < command.deadline {
                apply(command.id, command.route, command.action)
            } else {
                Some(CommandResult::Expired)
            };
            if let Some(result) = result {
                self.complete(command.id, result);
            }
        }
    }
    pub fn complete(&mut self, id: u64, result: CommandResult) {
        let _ = self.replies.push(Reply(id, result));
    }
}

struct CommandClient {
    commands: Producer<Command>,
    replies: Consumer<Reply>,
    next_id: u64,
}

impl CommandClient {
    fn submit(&mut self, route: RouteAddress, action: EffectAction) -> (u16, &'static str) {
        while self.replies.pop().is_ok() {}
        self.next_id = self.next_id.wrapping_add(1);
        let id = self.next_id;
        let deadline = Instant::now() + COMMAND_TIMEOUT;
        let reply_deadline = match action {
            EffectAction::Save(_) | EffectAction::Delete(_) | EffectAction::Transfer(_) => {
                Instant::now() + WRITE_TIMEOUT
            }
            _ => deadline,
        };
        if self.commands.is_abandoned()
            || self
                .commands
                .push(Command {
                    id,
                    deadline,
                    route,
                    action,
                })
                .is_err()
        {
            return (503, r#"{"error":"effects_command_unavailable"}"#);
        }
        loop {
            if let Ok(Reply(reply_id, result)) = self.replies.pop() {
                if reply_id == id {
                    return match result {
                        CommandResult::Applied => (200, r#"{"applied":true}"#),
                        CommandResult::Copied => (200, r#"{"copied":true}"#),
                        CommandResult::Moved => (200, r#"{"moved":true}"#),
                        CommandResult::TransferBusy => (503, r#"{"error":"effect_transfer_busy"}"#),
                        CommandResult::TransferConflict => {
                            (409, r#"{"error":"effect_destination_exists"}"#)
                        }
                        CommandResult::TransferFailed => {
                            (500, r#"{"error":"effect_transfer_failed"}"#)
                        }
                        CommandResult::TransferSuperseded => {
                            (409, r#"{"error":"effect_transfer_superseded"}"#)
                        }
                        CommandResult::Deleted => (200, r#"{"deleted":true}"#),
                        CommandResult::DeleteBusy => (503, r#"{"error":"effect_delete_busy"}"#),
                        CommandResult::DeleteFailed => (500, r#"{"error":"effect_delete_failed"}"#),
                        CommandResult::DeleteSuperseded => {
                            (409, r#"{"error":"effect_delete_superseded"}"#)
                        }
                        CommandResult::Saved => (200, r#"{"saved":true}"#),
                        CommandResult::SaveBusy => (503, r#"{"error":"effect_save_busy"}"#),
                        CommandResult::SaveFailed => (500, r#"{"error":"effect_save_failed"}"#),
                        CommandResult::SaveSuperseded => {
                            (409, r#"{"error":"effect_save_superseded"}"#)
                        }
                        CommandResult::RouteMissing => (404, r#"{"error":"route_not_found"}"#),
                        CommandResult::GraphMissing => {
                            (404, r#"{"error":"effect_graph_not_found"}"#)
                        }
                        CommandResult::ProgramMissing => {
                            (404, r#"{"error":"effect_program_not_found"}"#)
                        }
                        CommandResult::NodeMissing => (404, r#"{"error":"effect_node_not_found"}"#),
                        CommandResult::InvalidParameter => {
                            (422, r#"{"error":"invalid_effect_parameter"}"#)
                        }
                        CommandResult::Expired => (503, r#"{"error":"effects_command_expired"}"#),
                    };
                }
            }
            if Instant::now() >= reply_deadline {
                return (503, r#"{"error":"effects_command_timeout"}"#);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EffectRequest {
    group: u8,
    channel: u8,
    program: Option<EffectProgramRequest>,
    save: Option<EffectProgramRequest>,
    delete: Option<EffectProgramRequest>,
    copy: Option<EffectTransferRequest>,
    #[serde(rename = "move")]
    move_program: Option<EffectTransferRequest>,
    edit: Option<EffectEdit>,
    rename: Option<EffectRenameRequest>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EffectProgramRequest {
    bank_number: u16,
    program_number: u8,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EffectRenameRequest {
    bank_number: u16,
    program_number: u8,
    name: String,
}

impl EffectProgramRequest {
    fn address(self) -> Option<ProgramAddress> {
        (self.bank_number < 16_384 && self.program_number < 128).then_some(ProgramAddress {
            bank: self.bank_number,
            program: self.program_number,
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EffectTransferRequest {
    source: EffectProgramRequest,
    destination: EffectDestinationRequest,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EffectDestinationRequest {
    group: u8,
    channel: u8,
    bank_number: u16,
    program_number: u8,
}

impl EffectTransferRequest {
    fn action(self, moving: bool) -> Option<EffectAction> {
        let destination = self.destination;
        let route = RouteAddress::new(destination.group, destination.channel.checked_sub(1)?)?;
        let program = EffectProgramRequest {
            bank_number: destination.bank_number,
            program_number: destination.program_number,
        }
        .address()?;
        Some(EffectAction::Transfer(ProgramTransfer {
            source: self.source.address()?,
            destination: (route, program),
            moving,
        }))
    }
}

fn write_effects(
    request: &mut Request,
    client: &mut CommandClient,
    catalog: Option<&ProgramCatalog>,
) -> (u16, &'static str) {
    if request
        .headers()
        .iter()
        .any(|header| header.field.equiv("Origin"))
    {
        return (403, r#"{"error":"origin_not_allowed"}"#);
    }
    let json = request.headers().iter().any(|header| {
        header.field.equiv("Content-Type")
            && header
                .value
                .as_str()
                .split(';')
                .next()
                .is_some_and(|value| value.trim().eq_ignore_ascii_case("application/json"))
    });
    if !json {
        return (415, r#"{"error":"expected_application_json"}"#);
    }
    let Some(length) = request.body_length() else {
        return (411, r#"{"error":"content_length_required"}"#);
    };
    if length > MAX_EFFECT_BODY {
        return (413, r#"{"error":"effects_request_too_large"}"#);
    }
    let mut bytes = vec![0; length];
    let invalid = (400, r#"{"error":"invalid_effects_request"}"#);
    if request.as_reader().read_exact(&mut bytes).is_err() {
        return invalid;
    }
    let Ok(request) = serde_json::from_slice::<EffectRequest>(&bytes) else {
        return invalid;
    };
    let Some(route) = request
        .channel
        .checked_sub(1)
        .and_then(|channel| RouteAddress::new(request.group, channel))
    else {
        return invalid;
    };
    if let Some(rename) = request.rename {
        if request.program.is_some()
            || request.save.is_some()
            || request.delete.is_some()
            || request.edit.is_some()
            || request.copy.is_some()
            || request.move_program.is_some()
        {
            return invalid;
        }
        let Some(program) = (EffectProgramRequest {
            bank_number: rename.bank_number,
            program_number: rename.program_number,
        })
        .address() else {
            return invalid;
        };
        if !EffectGraph::valid_program_name(&rename.name) {
            return (422, r#"{"error":"invalid_effect_program_name"}"#);
        }
        let Some(catalog) = catalog else {
            return (404, r#"{"error":"effect_graph_not_found"}"#);
        };
        return match catalog.rename(route, program, rename.name, WRITE_TIMEOUT) {
            Some(RenameResult::Renamed) => (200, r#"{"renamed":true}"#),
            Some(RenameResult::RouteMissing) => (404, r#"{"error":"route_not_found"}"#),
            Some(RenameResult::ProgramMissing) => (404, r#"{"error":"effect_program_not_found"}"#),
            Some(RenameResult::Failed) => (500, r#"{"error":"effect_rename_failed"}"#),
            None => (503, r#"{"error":"effect_rename_unavailable"}"#),
        };
    }
    let action = match (
        request.program,
        request.save,
        request.delete,
        request.edit,
        request.copy,
        request.move_program,
    ) {
        (Some(program), None, None, None, None, None) => {
            program.address().map(EffectAction::Recall)
        }
        (None, Some(program), None, None, None, None) => program.address().map(EffectAction::Save),
        (None, None, Some(program), None, None, None) => {
            program.address().map(EffectAction::Delete)
        }
        (None, None, None, Some(edit), None, None) if edit.is_valid() => {
            Some(EffectAction::Edit(edit))
        }
        (None, None, None, None, Some(transfer), None) => transfer.action(false),
        (None, None, None, None, None, Some(transfer)) => transfer.action(true),
        _ => None,
    };
    let Some(action) = action else { return invalid };
    client.submit(route, action)
}

fn decode_search_name(value: &str) -> Option<String> {
    // Permit form-style spaces and percent-encoded UTF-8 (including Japanese names).
    if value.len() > 128 * 3 {
        return None;
    }
    let mut bytes = value.bytes();
    let mut decoded = Vec::with_capacity(value.len());
    while let Some(byte) = bytes.next() {
        decoded.push(match byte {
            b'+' => b' ',
            b'%' => {
                let hi = char::from(bytes.next()?).to_digit(16)? as u8;
                let lo = char::from(bytes.next()?).to_digit(16)? as u8;
                (hi << 4) | lo
            }
            _ => byte,
        });
    }
    let name = String::from_utf8(decoded).ok()?;
    EffectGraph::valid_program_name(&name).then(|| name.to_lowercase())
}

fn parse_program_query(
    query: Option<&str>,
    filters: bool,
    import: bool,
) -> Result<(RouteAddress, ProgramQuery, ImportOptions, Option<u128>), &'static str> {
    let invalid = || Err(r#"{"error":"invalid_effects_route"}"#);
    let invalid_filter = || Err(r#"{"error":"invalid_effects_query"}"#);
    let Some(query) = query else { return invalid() };
    let mut group = None;
    let mut channel = None;
    let mut filter = ProgramQuery::default();
    let mut dry_run = None;
    let mut skip_duplicates = None;
    let mut remap_duplicates = None;
    let mut confirmation_token = None;
    for pair in query.split('&') {
        let Some((key, value)) = pair.split_once('=') else {
            return invalid();
        };
        match key {
            "group" if group.is_none() => {
                let Ok(value) = value.parse::<u8>() else {
                    return invalid();
                };
                group = Some(value);
            }
            "channel" if channel.is_none() => {
                let Some(value) = value
                    .parse::<u8>()
                    .ok()
                    .and_then(|value| value.checked_sub(1))
                else {
                    return invalid();
                };
                channel = Some(value);
            }
            "dry_run" if import && dry_run.is_none() => {
                let Ok(value) = value.parse::<bool>() else {
                    return invalid_filter();
                };
                dry_run = Some(value);
            }
            "skip_duplicates" if import && skip_duplicates.is_none() => {
                let Ok(value) = value.parse::<bool>() else {
                    return invalid_filter();
                };
                skip_duplicates = Some(value);
            }
            "remap_duplicates" if import && remap_duplicates.is_none() => {
                let Ok(value) = value.parse::<bool>() else {
                    return invalid_filter();
                };
                remap_duplicates = Some(value);
            }
            "confirmation_token" if import && confirmation_token.is_none() => {
                if value.len() != 32 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                    return invalid_filter();
                }
                confirmation_token = u128::from_str_radix(value, 16).ok();
            }
            _ if !filters => return invalid_filter(),
            "bank_number" if filter.bank.is_none() => {
                let Some(value) = value.parse::<u16>().ok().filter(|&value| value < 16_384) else {
                    return invalid_filter();
                };
                filter.bank = Some(value);
            }
            "program_number" if filter.program.is_none() => {
                let Some(value) = value.parse::<u8>().ok().filter(|&value| value < 128) else {
                    return invalid_filter();
                };
                filter.program = Some(value);
            }
            "name" if filter.name.is_none() => {
                let Some(value) = decode_search_name(value) else {
                    return invalid_filter();
                };
                filter.name = Some(value);
            }
            "sort" if filter.sort.is_none() => {
                filter.sort = Some(match value {
                    "name" => ProgramSort::Name,
                    "bank_number" => ProgramSort::Bank,
                    "program_number" => ProgramSort::Number,
                    _ => return invalid_filter(),
                });
            }
            "order" if filter.order.is_none() => {
                filter.order = Some(match value {
                    "asc" => SortOrder::Ascending,
                    "desc" => SortOrder::Descending,
                    _ => return invalid_filter(),
                });
            }
            "page" if filter.page.is_none() => {
                let Some(page) = value.parse::<usize>().ok().filter(|&page| page >= 1) else {
                    return invalid_filter();
                };
                filter.page = Some(page);
            }
            "page_size" if filter.page_size.is_none() => {
                let Some(size) = value
                    .parse::<usize>()
                    .ok()
                    .filter(|size| (1..=128).contains(size))
                else {
                    return invalid_filter();
                };
                filter.page_size = Some(size);
            }
            _ => return invalid(),
        }
    }
    let Some(route) = group
        .zip(channel)
        .and_then(|(group, channel)| RouteAddress::new(group, channel))
    else {
        return invalid();
    };
    if (skip_duplicates == Some(true) && remap_duplicates == Some(true))
        || (dry_run == Some(true) && confirmation_token.is_some())
    {
        return invalid_filter();
    }
    Ok((
        route,
        filter,
        ImportOptions {
            dry_run: dry_run.unwrap_or(false),
            skip_duplicates: skip_duplicates.unwrap_or(false),
            remap_duplicates: remap_duplicates.unwrap_or(false),
        },
        confirmation_token,
    ))
}

fn list_effect_programs(query: Option<&str>, catalog: Option<&ProgramCatalog>) -> (u16, String) {
    let (route, filter, _, _) = match parse_program_query(query, true, false) {
        Ok(parsed) => parsed,
        Err(error) => return (400, error.into()),
    };
    let Some(catalog) = catalog else {
        return (404, r#"{"error":"effect_graph_not_found"}"#.into());
    };
    match catalog.get(route) {
        Some(entry) => (200, entry.list(route, &filter)),
        None => (404, r#"{"error":"route_not_found"}"#.into()),
    }
}

fn import_effect_programs(
    request: &mut Request,
    route: RouteAddress,
    catalog: &ProgramCatalog,
    options: ImportOptions,
    confirmation_token: Option<u128>,
) -> (u16, String) {
    if request
        .headers()
        .iter()
        .any(|header| header.field.equiv("Origin"))
    {
        return (403, r#"{"error":"origin_not_allowed"}"#.into());
    }
    let json = request.headers().iter().any(|header| {
        header.field.equiv("Content-Type")
            && header
                .value
                .as_str()
                .split(';')
                .next()
                .is_some_and(|value| value.trim().eq_ignore_ascii_case("application/json"))
    });
    if !json {
        return (415, r#"{"error":"expected_application_json"}"#.into());
    }
    let Some(length) = request.body_length() else {
        return (411, r#"{"error":"content_length_required"}"#.into());
    };
    if length > MAX_EFFECT_IMPORT_BYTES {
        return (413, r#"{"error":"effect_archive_too_large"}"#.into());
    }
    let mut bytes = vec![0; length];
    if request.as_reader().read_exact(&mut bytes).is_err() {
        return (400, r#"{"error":"invalid_effect_archive_body"}"#.into());
    }
    let (status, message) = match catalog.import(
        route,
        bytes,
        options,
        confirmation_token,
        WRITE_TIMEOUT,
    ) {
        Some(ImportResult::Imported(count, report)) => {
            return (
                200,
                serde_json::json!({"imported": count, "duplicates": report.duplicates, "remapped": report.remapped}).to_string(),
            );
        }
        Some(ImportResult::Preview(report, token)) => {
            return (
                200,
                serde_json::json!({"dry_run": true, "duplicates": report.duplicates,
                "candidates": report.candidates, "addable": report.addable,
                "remapped": report.remapped, "unassigned": report.unassigned,
                "confirmation_token": format!("{token:032x}"),
                "limit_exceeded": report.limit_exceeded})
                .to_string(),
            );
        }
        Some(ImportResult::Conflict(report)) => {
            return (
                409,
                serde_json::json!({"error":"effect_destination_exists",
                "duplicates": report.duplicates, "addable": report.addable})
                .to_string(),
            );
        }
        Some(ImportResult::Limit(report)) => {
            return (
                422,
                serde_json::json!({"error":"effect_import_limit_exceeded",
                "duplicates": report.duplicates, "addable": report.addable,
                "remapped": report.remapped, "unassigned": report.unassigned})
                .to_string(),
            );
        }
        Some(ImportResult::ConfirmationRequired) => {
            (409, r#"{"error":"effect_import_confirmation_required"}"#)
        }
        Some(ImportResult::Reconfirm) => (409, r#"{"error":"effect_import_reconfirm"}"#),
        Some(ImportResult::Invalid) => (422, r#"{"error":"invalid_effect_archive"}"#),
        Some(ImportResult::RouteMissing) => (404, r#"{"error":"route_not_found"}"#),
        Some(ImportResult::Failed) => (500, r#"{"error":"effect_import_failed"}"#),
        Some(ImportResult::Busy) | None => (503, r#"{"error":"effect_import_unavailable"}"#),
    };
    (status, message.into())
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineState {
    Running,
    WaitingForPcm,
}

#[derive(Clone, Copy, Serialize)]
pub struct Status {
    pub engine_state: EngineState,
    pub midi_connected: bool,
    pub pcm_connected: bool,
    pub active_voices: usize,
    pub xruns: u64,
    pub midi_rejected: u64,
    pub midi_recovery_discards: u64,
    pub midi_pcm_restart_discards: u64,
    pub midi_input_overruns: u64,
    pub render_max_us: Option<f64>,
    pub sample_rate_hz: Option<u32>,
    pub period_frames: Option<usize>,
    pub pcm_format: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mix_scenes: Option<MixSceneStatus>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub groovebox_playback: Option<PlaybackStatus>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub groovebox_save: Option<SongSaveStatus>,
}

#[derive(Clone, Copy, Serialize)]
pub struct SongSaveStatus {
    pub state: &'static str,
    pub unsaved_changes: bool,
    pub error: Option<&'static str>,
}

#[derive(Clone, Copy, Serialize)]
pub struct MixSceneStatus {
    pub edit_section: Option<usize>,
    pub assigned_scene: Option<u8>,
    pub last_recalled: Option<usize>,
    pub queued: Option<usize>,
    pub selected: Option<usize>,
    pub occupied: [bool; 8],
}

#[derive(Clone, Copy, Serialize)]
pub struct TrackMixStatus {
    pub index: usize,
    pub gain_db: f64,
    pub pan: f64,
    pub muted: bool,
    pub solo: bool,
    pub effective_muted: bool,
}

#[derive(Clone, Copy, Serialize)]
pub struct MpeStatus {
    pub zone: raspberry_pi_synth::midi::MpeZone,
    pub active_members: u8,
    pub available_members: u8,
    pub capacity: u8,
    pub manager_bend_semitones: u8,
    pub member_bend_semitones: u8,
    pub rejected_zone_changes: u64,
}

#[derive(Clone, Copy, Default, Serialize)]
pub struct RouteStatus {
    pub output_pair: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stream_missing_voice_frames: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vocoder: Option<VocoderStatus>,
    pub instrument: InstrumentKind,
    pub mpe_lower_members: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mpe: Option<MpeStatus>,
    pub group: u8,
    pub channel: u8,
    pub active_voices: usize,
    pub bank_number: Option<u16>,
    pub program_number: Option<u8>,
    #[serde(skip)]
    pub effects: Option<EffectStatus>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub track_mix: Option<TrackMixStatus>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recording_capacity_rejections: Option<u64>,
}

#[derive(Clone, Copy, Serialize)]
pub struct VocoderStatus {
    pub source: &'static str,
    pub ready: bool,
    pub buffered_frames: usize,
    pub buffer_underflows: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capture_xruns: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capture_queue_overruns: Option<u64>,
}

#[derive(Serialize)]
struct RouteResponse<'a> {
    #[serde(flatten)]
    route: &'a RouteStatus,
    effects: Option<NamedEffects<'a>>,
}

#[derive(Serialize)]
struct NamedEffects<'a> {
    #[serde(flatten)]
    status: &'a EffectStatus,
    #[serde(serialize_with = "serialize_effect_name")]
    name: Option<std::sync::Arc<str>>,
}

fn serialize_effect_name<S: serde::Serializer>(
    name: &Option<std::sync::Arc<str>>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    name.as_deref().serialize(serializer)
}

struct RouteStatuses(Vec<RouteStatus>);

impl Default for RouteStatuses {
    fn default() -> Self {
        Self(Vec::with_capacity(RouteAddress::COUNT))
    }
}

struct Snapshot {
    captured_at: Instant,
    sequence: u64,
    status: Status,
    parameters: Parameters,
    output: OutputParameters,
    active_program: Option<ProgramAddress>,
    routes: RouteStatuses,
}

#[derive(Serialize)]
struct SnapshotResponse<'a> {
    instance_id: &'a str,
    sequence: u64,
    age_ms: u128,
    status: Status,
    parameters: Parameters,
    output: OutputParameters,
    bank_number: Option<u16>,
    program_number: Option<u8>,
    preset_name: Option<&'a str>,
    routes: Vec<RouteResponse<'a>>,
}

pub struct Publisher {
    slot: Producer<Snapshot>,
    recycled: Consumer<RouteStatuses>,
    available: Option<RouteStatuses>,
    last_attempt: Option<Instant>,
    sequence: u64,
}

impl Publisher {
    /// Called at an audio block boundary. Publishing uses fixed storage and
    /// never waits for the HTTP thread.
    pub fn publish(
        &mut self,
        now: Instant,
        capture: impl FnOnce(
            &mut Vec<RouteStatus>,
        ) -> (Status, Parameters, OutputParameters, Option<ProgramAddress>),
    ) {
        if self
            .last_attempt
            .is_some_and(|last| now.duration_since(last) < UPDATE_INTERVAL)
        {
            return;
        }
        self.last_attempt = Some(now);
        if self.slot.is_full() {
            return;
        }
        let Some(mut routes) = self.available.take().or_else(|| self.recycled.pop().ok()) else {
            return;
        };
        routes.0.clear();
        let (status, parameters, output, active_program) = capture(&mut routes.0);
        let sequence = self.sequence + 1;
        match self.slot.push(Snapshot {
            captured_at: now,
            sequence,
            status,
            parameters,
            output,
            active_program,
            routes,
        }) {
            Ok(()) => self.sequence = sequence,
            Err(PushError::Full(snapshot)) => self.available = Some(snapshot.routes),
        }
    }
}

pub fn start(
    preset_name: Option<String>,
    catalog: Option<ProgramCatalog>,
) -> io::Result<(Publisher, EffectCommands)> {
    let (address, publisher, effects) = start_on(PORT, preset_name, catalog)?;
    eprintln!("Monitor: http://{address}{SNAPSHOT_PATH}");
    Ok((publisher, effects))
}

fn start_on(
    port: u16,
    preset_name: Option<String>,
    catalog: Option<ProgramCatalog>,
) -> io::Result<(SocketAddrV4, Publisher, EffectCommands)> {
    let address = SocketAddrV4::new(Ipv4Addr::LOCALHOST, port);
    let listener = std::net::TcpListener::bind(address)?;
    let std::net::SocketAddr::V4(address) = listener.local_addr()? else {
        unreachable!("monitor listener was bound to an IPv4 address");
    };
    let mut random = [0u8; 16];
    getrandom::fill(&mut random).map_err(io::Error::other)?;
    let instance_id = format!("{:032x}", u128::from_be_bytes(random));
    let server = Server::from_listener(listener, None).map_err(io::Error::other)?;
    let (slot, consumer) = RingBuffer::new(1);
    let (mut recycle, recycled) = RingBuffer::new(1);
    let _ = recycle.push(RouteStatuses::default());
    let (commands, incoming) = RingBuffer::new(1);
    let (replies, received) = RingBuffer::new(1);
    let client = CommandClient {
        commands,
        replies: received,
        next_id: 0,
    };
    std::thread::Builder::new()
        .name("synth-monitor".into())
        .spawn(move || {
            serve(
                server,
                consumer,
                recycle,
                instance_id,
                preset_name,
                client,
                catalog,
            )
        })?;
    Ok((
        address,
        Publisher {
            slot,
            recycled,
            available: Some(RouteStatuses::default()),
            last_attempt: None,
            sequence: 0,
        },
        EffectCommands {
            commands: incoming,
            replies,
        },
    ))
}

fn serve(
    server: Server,
    mut slot: Consumer<Snapshot>,
    mut recycle: Producer<RouteStatuses>,
    instance_id: String,
    preset_name: Option<String>,
    mut effects: CommandClient,
    catalog: Option<ProgramCatalog>,
) {
    let mut latest = None;
    while !slot.is_abandoned() {
        let request = match server.recv_timeout(Duration::from_millis(100)) {
            Ok(request) => request,
            Err(error) => {
                eprintln!("Monitor stopped: {error}");
                break;
            }
        };
        if let Ok(snapshot) = slot.pop() {
            if let Some(previous) = latest.replace(snapshot) {
                let _ = recycle.push(previous.routes);
            }
        }
        if let Some(request) = request {
            respond(
                request,
                latest.as_ref(),
                &instance_id,
                preset_name.as_deref(),
                &mut effects,
                catalog.as_ref(),
            );
        }
    }
}

fn respond(
    mut request: Request,
    latest: Option<&Snapshot>,
    instance_id: &str,
    preset_name: Option<&str>,
    effects: &mut CommandClient,
    catalog: Option<&ProgramCatalog>,
) {
    let mut hosts = request
        .headers()
        .iter()
        .filter(|header| header.field.equiv("Host"));
    let host_ok = hosts.next().is_some_and(|header| {
        let value = header.value.as_str();
        let name = if let Some((name, port)) = value.split_once(':') {
            if port.parse::<u16>().is_err() {
                return false;
            }
            name
        } else {
            value
        };
        name == "127.0.0.1" || name.eq_ignore_ascii_case("localhost")
    }) && hosts.next().is_none();

    let effect_path = request.url() == EFFECTS_PATH;
    let (path, query) = request
        .url()
        .split_once('?')
        .map_or((request.url(), None), |(path, query)| (path, Some(query)));
    let allow = if path == EFFECT_ARCHIVE_PATH {
        "GET, POST"
    } else if effect_path {
        "POST"
    } else {
        "GET"
    };
    let (status, body) = if !host_ok {
        (400, r#"{"error":"invalid_host"}"#.into())
    } else if path == EFFECT_ARCHIVE_PATH {
        match parse_program_query(query, false, request.method() == &Method::Post) {
            Err(error) => (400, error.into()),
            Ok((route, _, options, confirmation_token)) => match (request.method(), catalog) {
                (Method::Get, Some(catalog)) => match catalog.get(route) {
                    Some(entry) => (200, entry.archive.clone()),
                    None => (404, r#"{"error":"route_not_found"}"#.into()),
                },
                (Method::Post, Some(catalog)) => import_effect_programs(
                    &mut request,
                    route,
                    catalog,
                    options,
                    confirmation_token,
                ),
                (Method::Get | Method::Post, None) => {
                    (404, r#"{"error":"effect_graph_not_found"}"#.into())
                }
                _ => (405, r#"{"error":"method_not_allowed"}"#.into()),
            },
        }
    } else if path == EFFECT_PROGRAMS_PATH {
        if request.method() == &Method::Get {
            list_effect_programs(query, catalog)
        } else {
            (405, r#"{"error":"method_not_allowed"}"#.into())
        }
    } else if effect_path {
        if request.method() == &Method::Post {
            let (status, body) = write_effects(&mut request, effects, catalog);
            (status, body.into())
        } else {
            (405, r#"{"error":"method_not_allowed"}"#.into())
        }
    } else if request.url() != SNAPSHOT_PATH {
        (404, r#"{"error":"not_found"}"#.into())
    } else if request.method() != &Method::Get {
        (405, r#"{"error":"method_not_allowed"}"#.into())
    } else if let Some(snapshot) = latest {
        let age = snapshot.captured_at.elapsed();
        if age >= STALE_AFTER {
            (503, r#"{"error":"stale_snapshot"}"#.into())
        } else {
            let program_name = snapshot.active_program.map(|address| {
                if address.bank == 0 {
                    address.program.to_string()
                } else {
                    format!("{}/{}", address.bank, address.program)
                }
            });
            let payload = SnapshotResponse {
                instance_id,
                sequence: snapshot.sequence,
                age_ms: age.as_millis(),
                status: snapshot.status,
                parameters: snapshot.parameters,
                output: snapshot.output,
                bank_number: snapshot.active_program.map(|address| address.bank),
                program_number: snapshot.active_program.map(|address| address.program),
                preset_name: program_name.as_deref().or(preset_name),
                routes: snapshot
                    .routes
                    .0
                    .iter()
                    .map(|route| RouteResponse {
                        route,
                        effects: route.effects.as_ref().map(|status| {
                            let name = status
                                .program_address()
                                .zip(RouteAddress::new(route.group, route.channel - 1))
                                .and_then(|(program, address)| catalog?.name(address, program));
                            NamedEffects { status, name }
                        }),
                    })
                    .collect(),
            };
            match serde_json::to_string(&payload) {
                Ok(json) => (200, json),
                Err(_) => (500, r#"{"error":"serialization_failed"}"#.into()),
            }
        }
    } else {
        (503, r#"{"error":"snapshot_not_ready"}"#.into())
    };
    let mut response = Response::from_string(body)
        .with_status_code(StatusCode(status))
        .with_header(Header::from_bytes("Content-Type", "application/json").unwrap())
        .with_header(Header::from_bytes("Cache-Control", "no-store").unwrap());
    if status == 405 {
        response.add_header(Header::from_bytes("Allow", allow).unwrap());
    }
    if status == 503 {
        response.add_header(Header::from_bytes("Retry-After", "1").unwrap());
    }
    // A client disconnect affects only its response.
    let _ = request.respond(response);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpStream;

    fn request(
        address: SocketAddrV4,
        method: &str,
        path: &str,
        host: &str,
    ) -> (u16, String, serde_json::Value) {
        let mut stream = TcpStream::connect(address).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        write!(
            stream,
            "{method} {path} HTTP/1.0\r\nHost: {host}\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        let mut raw = String::new();
        stream.read_to_string(&mut raw).unwrap();
        let (headers, body) = raw.split_once("\r\n\r\n").unwrap();
        let status = headers.split_whitespace().nth(1).unwrap().parse().unwrap();
        (
            status,
            headers.to_ascii_lowercase(),
            serde_json::from_str(body).unwrap(),
        )
    }

    #[test]
    fn serves_current_json_and_rejects_writes_and_stale_data() {
        let (address, mut publisher, _effects) =
            start_on(0, Some("test-patch".into()), None).unwrap();
        assert!(address.ip().is_loopback());
        let get = || request(address, "GET", SNAPSHOT_PATH, "127.0.0.1");
        let (code, headers, body) = get();
        assert_eq!(code, 503);
        assert!(headers.contains("retry-after: 1"));
        assert_eq!(body["error"], "snapshot_not_ready");
        let (code, headers, _) = request(address, "POST", SNAPSHOT_PATH, "localhost");
        assert_eq!(code, 405);
        assert!(headers.contains("allow: get"));
        assert_eq!(request(address, "GET", "/unknown", "localhost").0, 404);
        assert_eq!(
            request(address, "GET", SNAPSHOT_PATH, "example.test").0,
            400
        );

        let status = Status {
            engine_state: EngineState::WaitingForPcm,
            midi_connected: false,
            pcm_connected: false,
            active_voices: 0,
            xruns: 3,
            midi_rejected: 0,
            midi_recovery_discards: 0,
            midi_pcm_restart_discards: 0,
            midi_input_overruns: 0,
            render_max_us: None,
            sample_rate_hz: None,
            period_frames: None,
            pcm_format: None,
            mix_scenes: None,
            groovebox_playback: None,
            groovebox_save: None,
        };
        let start = Instant::now();
        publisher.publish(start - Duration::from_secs(4), |_| {
            (
                status,
                Parameters::default(),
                OutputParameters::default(),
                None,
            )
        });
        let (code, _, body) = get();
        assert_eq!(code, 503);
        assert_eq!(body["error"], "stale_snapshot");

        let mut status = status;
        status.engine_state = EngineState::Running;
        status.pcm_connected = true;
        status.sample_rate_hz = Some(48_000);
        status.period_frames = Some(128);
        status.pcm_format = Some("S16_LE");
        let parameters = Parameters {
            gain_db: -12.0,
            ..Parameters::default()
        };
        publisher.publish(start, |routes| {
            routes.push(RouteStatus {
                vocoder: Some(VocoderStatus {
                    source: "microphone",
                    ready: true,
                    buffered_frames: 384,
                    buffer_underflows: 2,
                    capture_xruns: Some(1),
                    capture_queue_overruns: Some(0),
                }),
                ..RouteStatus::default()
            });
            routes.push(RouteStatus::default());
            (status, parameters, OutputParameters::default(), None)
        });
        publisher.publish(start + Duration::from_millis(1), |_| {
            panic!("published faster than 1 Hz")
        });
        let (code, headers, body) = get();
        assert_eq!(code, 200);
        assert!(headers.contains("cache-control: no-store"));
        assert_eq!(body["sequence"], 2);
        assert_eq!(body["instance_id"].as_str().unwrap().len(), 32);
        assert!(body["age_ms"].as_u64().unwrap() < 3_000);
        assert_eq!(body["status"]["engine_state"], "running");
        assert_eq!(body["status"]["sample_rate_hz"], 48_000);
        assert_eq!(body["status"]["period_frames"], 128);
        assert_eq!(body["status"]["pcm_format"], "S16_LE");
        assert_eq!(body["status"]["xruns"], 3);
        let vocoder = &body["routes"][0]["vocoder"];
        assert_eq!(vocoder["source"], "microphone");
        assert_eq!(vocoder["ready"], true);
        assert_eq!(vocoder["buffered_frames"], 384);
        assert_eq!(vocoder["buffer_underflows"], 2);
        assert_eq!(vocoder["capture_xruns"], 1);
        assert_eq!(vocoder["capture_queue_overruns"], 0);
        assert!(body["routes"][1].get("vocoder").is_none());
        assert_eq!(body["parameters"]["gain_db"], -12.0);
        assert_eq!(body["preset_name"], "test-patch");
    }
}
