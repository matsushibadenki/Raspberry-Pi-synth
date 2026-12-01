//! Short-lived ALSA client for MIDI-CI inventory. No raw UMP stream is opened.

use super::{
    InputName,
    ci_message::{self, ProfileReply, Reply},
    ci_property::{self, PropertyMessage, Resource},
};
use alsa::{
    Direction,
    poll::{self, Descriptors},
    seq::{
        Addr, ClientIter, Event, EventType, PortCap, PortInfo, PortIter, PortSubscribe, PortType,
        Seq,
    },
};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    error::Error,
    io,
    time::{Duration, Instant},
};

const MAX_PATHS: usize = 128;
const MAX_RESPONDERS: usize = 32;
const PROPERTY_TIMEOUT: Duration = Duration::from_secs(6);
const MAX_PROPERTY_QUERIES: usize = 128;
const MAX_PROFILE_QUERIES: usize = 128;
const PROFILE_REPLY_BUDGET: usize = 4 * 1024 * 1024;
const PROFILE_TIMEOUT: Duration = Duration::from_secs(3);
const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Serialize)]
pub struct Inventory {
    probes: Vec<Probe>,
    omitted_paths: usize,
    reply_errors: Vec<String>,
}

#[derive(Serialize)]
struct Probe {
    destination: String,
    name: InputName,
    status: &'static str,
    error: Option<String>,
    responders: Vec<Responder>,
}

#[derive(Serialize)]
struct Responder {
    source: String,
    #[serde(flatten)]
    reply: Reply,
    profiles: Profiles,
    property_exchange: PropertyExchange,
}

#[derive(Serialize)]
struct PropertyExchange {
    status: &'static str,
    error: Option<String>,
    capabilities: Option<ci_property::Capabilities>,
    response_status: Option<u16>,
    device_info: Option<serde_json::Value>,
    resource_list: ListResult,
    channel_list: ListResult,
    program_lists: Vec<ProgramList>,
    omitted_program_lists: usize,
    #[serde(skip)]
    transfer: ci_property::JsonTransfer,
}

impl PropertyExchange {
    fn new(advertised: bool) -> Self {
        Self {
            status: if advertised {
                "not_queried"
            } else {
                "not_advertised"
            },
            error: None,
            capabilities: None,
            response_status: None,
            device_info: None,
            resource_list: ListResult::new(),
            channel_list: ListResult::new(),
            program_lists: Vec::new(),
            omitted_program_lists: 0,
            transfer: ci_property::JsonTransfer::default(),
        }
    }
}

#[derive(Serialize)]
struct ProgramList {
    resource_id: String,
    paginated: bool,
    total_count: Option<u64>,
    #[serde(flatten)]
    result: ListResult,
}

impl PropertyExchange {
    fn prepare_program_lists(&mut self) {
        let Some(declaration) = self
            .resource_list
            .entries
            .as_ref()
            .and_then(serde_json::Value::as_array)
            .and_then(|entries| {
                entries.iter().find(|entry| {
                    entry.get("resource").and_then(serde_json::Value::as_str) == Some("ProgramList")
                        && entry
                            .get("canGet")
                            .and_then(serde_json::Value::as_bool)
                            .unwrap_or(true)
                })
            })
        else {
            return;
        };
        let paginated = declaration
            .get("canPaginate")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        let Some(channels) = self
            .channel_list
            .entries
            .as_ref()
            .and_then(serde_json::Value::as_array)
        else {
            return;
        };
        let mut seen = std::collections::BTreeSet::new();
        for link in channels
            .iter()
            .filter_map(|channel| channel.get("links").and_then(serde_json::Value::as_array))
            .flatten()
            .filter(|link| {
                link.get("resource").and_then(serde_json::Value::as_str) == Some("ProgramList")
            })
        {
            let Some(id) = link.get("resId").and_then(serde_json::Value::as_str) else {
                continue;
            };
            if !(1..=36).contains(&id.len())
                || !id
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
                || !seen.insert(id)
            {
                continue;
            }
            if self.program_lists.len() == 4 {
                self.omitted_program_lists += 1;
                continue;
            }
            self.program_lists.push(ProgramList {
                resource_id: id.to_owned(),
                paginated,
                total_count: None,
                result: ListResult::new(),
            });
        }
    }

    fn send_next_program_list(
        &mut self,
        seq: &Seq,
        local: Addr,
        target: Addr,
        initiator: u32,
        responder: u32,
    ) -> bool {
        for (index, list) in self.program_lists.iter_mut().enumerate() {
            if list.result.status != "not_queried" {
                continue;
            }
            let request = ci_property::get_programs(
                initiator,
                responder,
                index as u8,
                &list.resource_id,
                list.paginated,
            );
            if list.result.send(seq, local, target, &request) {
                return true;
            }
        }
        false
    }
}

#[derive(Serialize)]
struct ListResult {
    status: &'static str,
    response_status: Option<u16>,
    error: Option<String>,
    entries: Option<serde_json::Value>,
}

impl ListResult {
    fn new() -> Self {
        Self {
            status: "not_queried",
            response_status: None,
            error: None,
            entries: None,
        }
    }

    fn send(&mut self, seq: &Seq, local: Addr, target: Addr, request: &[u8]) -> bool {
        match send_sysex(seq, local, target, request) {
            Ok(()) => {
                self.status = "pending";
                true
            }
            Err(error) => {
                self.status = "unavailable";
                self.error = Some(error.to_string());
                false
            }
        }
    }
}

#[derive(Serialize)]
struct Profiles {
    status: &'static str,
    error: Option<String>,
    replies: Vec<ScopedProfiles>,
}

#[derive(Serialize)]
struct ScopedProfiles {
    source: String,
    #[serde(flatten)]
    reply: ProfileReply,
}

#[derive(Default)]
struct SysEx {
    bytes: Vec<u8>,
}

impl SysEx {
    fn receive(&mut self, bytes: &[u8], mut receive_message: impl FnMut(&[u8]) -> bool) -> bool {
        for &byte in bytes {
            match byte {
                0xf0 => {
                    self.bytes.clear();
                    self.bytes.push(byte);
                }
                0xf7 if !self.bytes.is_empty() => {
                    self.bytes.push(byte);
                    let stop = receive_message(&self.bytes);
                    self.bytes.clear();
                    if stop {
                        return true;
                    }
                }
                0..=127
                    if !self.bytes.is_empty()
                        && self.bytes.len() < ci_message::MAX_SYSEX_BYTES - 1 =>
                {
                    self.bytes.push(byte);
                }
                _ => self.bytes.clear(),
            }
        }
        false
    }
}

pub fn discover() -> Result<Inventory, Box<dyn Error>> {
    let seq = Seq::open(None, None, true)?;
    seq.set_client_name(c"Raspberry Pi Synth MIDI-CI")?;
    seq.set_client_event_filter(EventType::Sysex as i32)?;
    seq.set_client_pool_input(1024)?;
    seq.input()
        .set_input_buffer_size((2 * ci_message::MAX_SYSEX_BYTES) as u32)?;
    let client_id = seq.client_id()?;
    let port = seq.create_simple_port(
        c"Discovery",
        PortCap::READ | PortCap::WRITE | PortCap::SUBS_READ | PortCap::SUBS_WRITE,
        PortType::MIDI_GENERIC | PortType::APPLICATION,
    )?;
    let local = Addr {
        client: client_id,
        port,
    };
    let mut input_buffers = BTreeMap::new();
    let mut probes = Vec::new();
    let mut omitted_paths = 0;
    let mut reply_errors = Vec::new();
    let mut random = [0; 4];
    getrandom::fill(&mut random).map_err(io::Error::other)?;
    // Reserve a distinct temporary MUID for each path, including v1 replies
    // that cannot echo the output path ID.
    let base = u32::from_ne_bytes(random) % (ci_message::MUID_LIMIT - MAX_PATHS as u32 - 1) + 1;
    let mut targets = Vec::new();

    for client in ClientIter::new(&seq) {
        let client_id = client.get_client();
        let name = client.get_name()?;
        if client_id == 0 || client_id == local.client || name == "Midi Through" {
            continue;
        }
        let ports: Vec<_> = PortIter::new(&seq, client_id)
            .filter(|port| {
                port.get_type().contains(PortType::MIDI_GENERIC)
                    && !port.get_capability().contains(PortCap::NO_EXPORT)
            })
            .collect();
        let mut outputs = ports
            .iter()
            .filter(|port| {
                port.get_capability()
                    .contains(PortCap::WRITE | PortCap::SUBS_WRITE)
            })
            .peekable();
        if outputs.peek().is_none() {
            continue;
        }
        let readers: Vec<_> = ports
            .iter()
            .filter(|port| {
                port.get_capability()
                    .contains(PortCap::READ | PortCap::SUBS_READ)
            })
            .collect();
        let mut has_return_path = false;
        // Subscribe once per source, including paired input/output ports.
        for (index, output) in outputs.enumerate() {
            if probes.len() == MAX_PATHS {
                omitted_paths += 1;
                continue;
            }
            if index == 0 {
                for source in &readers {
                    let source = source.addr();
                    match subscribe(&seq, source, local) {
                        Ok(()) => {
                            input_buffers.insert(key(source), SysEx::default());
                            has_return_path = true;
                        }
                        Err(error) => reply_errors.push(format!("{}: {error}", address(source))),
                    }
                }
            }
            let target = output.addr();
            targets.push(target);
            probes.push(Probe {
                destination: address(target),
                name: InputName {
                    client: name.to_owned(),
                    port: port_name(output),
                },
                status: if has_return_path {
                    "pending"
                } else {
                    "unavailable"
                },
                error: (!has_return_path)
                    .then(|| "no subscribable reply path on ALSA client".into()),
                responders: Vec::new(),
            });
        }
    }

    // Open the ALSA subscriber path to activate hardware transmission.
    let mut sent = false;
    for (index, (target, probe)) in targets.iter().copied().zip(&mut probes).enumerate() {
        if probe.status != "pending" {
            continue;
        }
        let request = ci_message::inquiry(base + index as u32, index as u8);
        let result =
            subscribe(&seq, local, target).and_then(|()| send_sysex(&seq, local, target, &request));
        match result {
            Ok(()) => sent = true,
            Err(error) => {
                probe.status = "unavailable";
                probe.error = Some(error.to_string());
            }
        }
    }

    if sent {
        let deadline = Instant::now() + DISCOVERY_TIMEOUT;
        if let Err(error) = collect(&seq, deadline, &mut input_buffers, |source, bytes| {
            if let Some((muid, reply)) = Reply::parse(bytes) {
                if let Some(index) = probe_index(muid, base, probes.len()) {
                    let probe = &mut probes[index];
                    if targets[index].client == source.client
                        && matches!(probe.status, "pending" | "replied")
                        && reply
                            .output_path_id
                            .is_none_or(|path| usize::from(path) == index)
                        && probe.responders.len() < MAX_RESPONDERS
                    {
                        let source = address(source);
                        if !probe.responders.iter().any(|existing| {
                            existing.source == source
                                && existing.reply.muid == reply.muid
                                && existing.reply.function_block == reply.function_block
                        }) {
                            let profiles = Profiles {
                                status: if reply.supports_profiles() {
                                    "not_queried"
                                } else {
                                    "not_advertised"
                                },
                                error: None,
                                replies: Vec::new(),
                            };
                            let property_exchange =
                                PropertyExchange::new(reply.supports_property_exchange());
                            probe.responders.push(Responder {
                                source,
                                reply,
                                profiles,
                                property_exchange,
                            });
                            probe.status = "replied";
                        }
                    }
                }
            }
            false
        }) {
            reply_errors.push(error.to_string());
            for probe in probes.iter_mut().filter(|probe| probe.status == "pending") {
                probe.status = "incomplete";
            }
        }
    }
    for probe in probes.iter_mut().filter(|probe| probe.status == "pending") {
        probe.status = "no_reply";
    }
    query_profiles(&seq, local, base, &targets, &mut input_buffers, &mut probes);
    query_properties(&seq, local, base, &targets, &mut input_buffers, &mut probes);
    query_lists(&seq, local, base, &targets, &mut input_buffers, &mut probes);
    Ok(Inventory {
        probes,
        omitted_paths,
        reply_errors,
    })
}

fn query_profiles(
    seq: &Seq,
    local: Addr,
    base: u32,
    targets: &[Addr],
    buffers: &mut BTreeMap<(i32, i32), SysEx>,
    probes: &mut [Probe],
) {
    let mut sent = 0;
    let mut pending = 0;
    for (index, probe) in probes.iter_mut().enumerate() {
        let mut muid_counts = BTreeMap::new();
        for responder in &probe.responders {
            *muid_counts.entry(responder.reply.muid).or_insert(0) += 1;
        }
        for responder in &mut probe.responders {
            if !responder.reply.supports_profiles() {
                continue;
            }
            if muid_counts[&responder.reply.muid] > 1 {
                responder.profiles.status = "ambiguous_muid";
                continue;
            }
            if sent == MAX_PROFILE_QUERIES {
                responder.profiles.status = "limit_reached";
                continue;
            }
            sent += 1;
            let inquiry = ci_message::profile_inquiry(base + index as u32, responder.reply.muid);
            match send_sysex(seq, local, targets[index], &inquiry) {
                Ok(()) => {
                    responder.profiles.status = "pending";
                    pending += 1;
                }
                Err(error) => {
                    responder.profiles.status = "unavailable";
                    responder.profiles.error = Some(error.to_string());
                }
            }
        }
    }
    if pending == 0 {
        return;
    }

    let mut budget = PROFILE_REPLY_BUDGET;
    let result = collect(
        seq,
        Instant::now() + PROFILE_TIMEOUT,
        buffers,
        |source, bytes| {
            let Some((muid, target, reply)) = ProfileReply::parse(bytes) else {
                return false;
            };
            let Some(index) = probe_index(target, base, probes.len()) else {
                return false;
            };
            if source.client != targets[index].client {
                return false;
            }
            let source = address(source);
            let Some(responder) = probes[index].responders.iter_mut().find(|responder| {
                responder.reply.muid == muid && responder.profiles.status == "pending"
            }) else {
                return false;
            };
            let profiles = &mut responder.profiles;
            if bytes.len() > budget {
                profiles.status = "limit_reached";
                pending -= 1;
                return pending == 0;
            }
            budget -= bytes.len();
            let final_reply = reply.is_final();
            if let Some(previous) = profiles.replies.iter_mut().find(|previous| {
                previous.source == source && previous.reply.device_id == reply.device_id
            }) {
                previous.reply = reply;
            } else {
                profiles.replies.push(ScopedProfiles { source, reply });
            }
            if final_reply {
                profiles.status = "replied";
                pending -= 1;
            }
            pending == 0
        },
    );

    for responder in probes.iter_mut().flat_map(|probe| &mut probe.responders) {
        let profiles = &mut responder.profiles;
        if profiles.status == "pending" {
            profiles.status = if result.is_err() || !profiles.replies.is_empty() {
                "incomplete"
            } else {
                "no_reply"
            };
            profiles.error = result.as_ref().err().map(ToString::to_string);
        }
    }
}

fn query_properties(
    seq: &Seq,
    local: Addr,
    base: u32,
    targets: &[Addr],
    buffers: &mut BTreeMap<(i32, i32), SysEx>,
    probes: &mut [Probe],
) {
    let mut sent = 0;
    let mut pending = 0;
    for (index, probe) in probes.iter_mut().enumerate() {
        let mut muid_counts = BTreeMap::new();
        for responder in &probe.responders {
            *muid_counts.entry(responder.reply.muid).or_insert(0) += 1;
        }
        for responder in &mut probe.responders {
            if !responder.reply.supports_property_exchange() {
                continue;
            }
            let exchange = &mut responder.property_exchange;
            let muid = responder.reply.muid;
            if muid_counts[&muid] > 1 {
                exchange.status = "ambiguous_muid";
                continue;
            }
            if sent == MAX_PROPERTY_QUERIES {
                exchange.status = "limit_reached";
                continue;
            }
            sent += 1;
            let request = ci_property::capability_inquiry(base + index as u32, muid);
            match send_sysex(seq, local, targets[index], &request) {
                Ok(()) => {
                    exchange.status = "awaiting_capabilities";
                    pending += 1;
                }
                Err(error) => {
                    exchange.status = "unavailable";
                    exchange.error = Some(error.to_string());
                }
            }
        }
    }
    if pending == 0 {
        return;
    }

    let result = collect(
        seq,
        Instant::now() + PROPERTY_TIMEOUT,
        buffers,
        |source, bytes| {
            let Some(response) = ci_property::Response::parse(bytes) else {
                return false;
            };
            let Some(index) = probe_index(response.target, base, probes.len()) else {
                return false;
            };
            if source.client != targets[index].client {
                return false;
            }
            let Some(responder) = probes[index].responders.iter_mut().find(|responder| {
                responder.reply.muid == response.source && responder.source == address(source)
            }) else {
                return false;
            };
            let exchange = &mut responder.property_exchange;
            match response.message {
                PropertyMessage::Capabilities(caps)
                    if exchange.status == "awaiting_capabilities" =>
                {
                    let supported =
                        caps.simultaneous_requests > 0 && caps.major_version.unwrap_or(0) == 0;
                    exchange.capabilities = Some(caps);
                    if supported {
                        let inquiry = ci_property::get(
                            response.target,
                            response.source,
                            Resource::DeviceInfo,
                        );
                        match send_sysex(seq, local, targets[index], &inquiry) {
                            Ok(()) => {
                                exchange.status = "awaiting_device_info";
                                return false;
                            }
                            Err(error) => {
                                exchange.status = "unavailable";
                                exchange.error = Some(error.to_string());
                            }
                        }
                    } else {
                        exchange.status = "unsupported_capabilities";
                    }
                }
                PropertyMessage::Resource(chunk)
                    if exchange.status == "awaiting_device_info"
                        && chunk.resource == Resource::DeviceInfo =>
                {
                    let outcome = exchange.transfer.receive(chunk);
                    exchange.response_status = exchange.transfer.response_status;
                    match outcome {
                        Ok(None) => return false,
                        Ok(Some(info)) => {
                            exchange.device_info = Some(info);
                            exchange.status = "replied";
                        }
                        Err(error) => {
                            exchange.status = "device_info_error";
                            exchange.error = Some(error.into());
                        }
                    }
                    exchange.transfer = ci_property::JsonTransfer::default();
                }
                _ => return false,
            }
            pending -= 1;
            pending == 0
        },
    );

    for responder in probes.iter_mut().flat_map(|probe| &mut probe.responders) {
        let exchange = &mut responder.property_exchange;
        exchange.status = match (
            exchange.status,
            result.is_err(),
            exchange.transfer.started(),
        ) {
            ("awaiting_capabilities" | "awaiting_device_info", true, _) => "incomplete",
            ("awaiting_capabilities", _, _) => "no_capabilities_reply",
            ("awaiting_device_info", _, true) => "incomplete",
            ("awaiting_device_info", _, false) => "no_device_info_reply",
            _ => continue,
        };
        exchange.error = result.as_ref().err().map(ToString::to_string);
        exchange.transfer = ci_property::JsonTransfer::default();
    }
}

fn query_lists(
    seq: &Seq,
    local: Addr,
    base: u32,
    targets: &[Addr],
    buffers: &mut BTreeMap<(i32, i32), SysEx>,
    probes: &mut [Probe],
) {
    let mut pending = 0;
    for (index, probe) in probes.iter_mut().enumerate() {
        for responder in &mut probe.responders {
            let exchange = &mut responder.property_exchange;
            if !exchange.capabilities.as_ref().is_some_and(|caps| {
                caps.simultaneous_requests > 0 && caps.major_version.unwrap_or(0) == 0
            }) {
                continue;
            }
            let request = ci_property::get(
                base + index as u32,
                responder.reply.muid,
                Resource::ResourceList,
            );
            if exchange
                .resource_list
                .send(seq, local, targets[index], &request)
            {
                pending += 1;
            }
        }
    }
    if pending == 0 {
        return;
    }

    let result = collect(
        seq,
        Instant::now() + PROPERTY_TIMEOUT,
        buffers,
        |source, bytes| {
            let Some(response) = ci_property::Response::parse(bytes) else {
                return false;
            };
            let PropertyMessage::Resource(chunk) = response.message else {
                return false;
            };
            let Some(index) = probe_index(response.target, base, probes.len()) else {
                return false;
            };
            if targets[index].client != source.client {
                return false;
            }
            let source = address(source);
            let Some(responder) = probes[index].responders.iter_mut().find(|responder| {
                responder.reply.muid == response.source && responder.source == source
            }) else {
                return false;
            };
            let exchange = &mut responder.property_exchange;
            let resource = chunk.resource;
            let list = match resource {
                Resource::ResourceList => &mut exchange.resource_list,
                Resource::ChannelList => &mut exchange.channel_list,
                Resource::ProgramList(index) => {
                    let Some(list) = exchange.program_lists.get_mut(usize::from(index)) else {
                        return false;
                    };
                    &mut list.result
                }
                Resource::DeviceInfo => return false,
            };
            if list.status != "pending" {
                return false;
            }
            let outcome = exchange.transfer.receive(chunk);
            list.response_status = exchange.transfer.response_status;
            match outcome {
                Ok(None) => return false,
                Ok(Some(entries)) => {
                    list.status = "replied";
                    list.entries = Some(entries);
                }
                Err(error) => {
                    list.status = "resource_error";
                    list.error = Some(error.into());
                }
            }
            let replied = list.status == "replied";
            if let Resource::ProgramList(index) = resource {
                exchange.program_lists[usize::from(index)].total_count =
                    exchange.transfer.total_count;
            }
            exchange.transfer = ci_property::JsonTransfer::default();
            if resource == Resource::ResourceList && replied {
                let readable = exchange
                    .resource_list
                    .entries
                    .as_ref()
                    .and_then(serde_json::Value::as_array)
                    .is_some_and(|entries| {
                        entries.iter().any(|entry| {
                            entry.get("resource").and_then(serde_json::Value::as_str)
                                == Some("ChannelList")
                                && entry
                                    .get("canGet")
                                    .and_then(serde_json::Value::as_bool)
                                    .unwrap_or(true)
                        })
                    });
                if readable {
                    let request =
                        ci_property::get(response.target, response.source, Resource::ChannelList);
                    if exchange
                        .channel_list
                        .send(seq, local, targets[index], &request)
                    {
                        return false;
                    }
                } else {
                    exchange.channel_list.status = "not_advertised";
                }
            }
            if resource == Resource::ChannelList && replied {
                exchange.prepare_program_lists();
            }
            if matches!(resource, Resource::ChannelList | Resource::ProgramList(_))
                && exchange.send_next_program_list(
                    seq,
                    local,
                    targets[index],
                    response.target,
                    response.source,
                )
            {
                return false;
            }
            pending -= 1;
            pending == 0
        },
    );

    for responder in probes.iter_mut().flat_map(|probe| &mut probe.responders) {
        let exchange = &mut responder.property_exchange;
        for list in [&mut exchange.resource_list, &mut exchange.channel_list]
            .into_iter()
            .chain(
                exchange
                    .program_lists
                    .iter_mut()
                    .map(|program| &mut program.result),
            )
        {
            if list.status == "pending" {
                list.status = if result.is_err() || exchange.transfer.started() {
                    "incomplete"
                } else {
                    "no_reply"
                };
                list.error = result.as_ref().err().map(ToString::to_string);
            }
        }
        exchange.transfer = ci_property::JsonTransfer::default();
    }
}

fn probe_index(muid: u32, base: u32, count: usize) -> Option<usize> {
    let index = muid.checked_sub(base)? as usize;
    (index < count).then_some(index)
}

fn send_sysex(seq: &Seq, local: Addr, target: Addr, bytes: &[u8]) -> alsa::Result<()> {
    let mut event = Event::new_ext(EventType::Sysex, bytes);
    event.set_direct();
    event.set_source(local.port);
    event.set_dest(target);
    seq.event_output_direct(&mut event).map(drop)
}

fn collect(
    seq: &Seq,
    deadline: Instant,
    buffers: &mut BTreeMap<(i32, i32), SysEx>,
    mut receive: impl FnMut(Addr, &[u8]) -> bool,
) -> alsa::Result<()> {
    let descriptors = (seq, Some(Direction::Capture));
    let mut fds = descriptors.get()?;
    let mut input = seq.input();
    while Instant::now() < deadline {
        match input.event_input() {
            Ok(event) if event.get_type() == EventType::Sysex => {
                let source = event.get_source();
                if let (Some(buffer), Some(bytes)) =
                    (buffers.get_mut(&key(source)), event.get_ext())
                {
                    if buffer.receive(bytes, |message| receive(source, message)) {
                        break;
                    }
                }
            }
            Ok(_) => {}
            Err(error) if error.errno() == libc::EAGAIN => {
                let remaining = deadline.saturating_duration_since(Instant::now());
                let ms = remaining.as_nanos().div_ceil(1_000_000) as i32;
                match poll::poll(&mut fds, ms) {
                    Ok(0) => break,
                    Ok(_) => {}
                    Err(error) if error.errno() == libc::EINTR => {}
                    Err(error) => return Err(error),
                }
            }
            Err(error) if error.errno() == libc::EINTR => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

fn subscribe(seq: &Seq, source: Addr, destination: Addr) -> alsa::Result<()> {
    let subscription = PortSubscribe::empty()?;
    subscription.set_sender(source);
    subscription.set_dest(destination);
    seq.subscribe_port(&subscription)
}

fn key(address: Addr) -> (i32, i32) {
    (address.client, address.port)
}

fn address(address: Addr) -> String {
    format!("{}:{}", address.client, address.port)
}

fn port_name(port: &PortInfo) -> String {
    port.get_name().unwrap_or("").to_owned()
}
