//! Validated, bounded stereo render plans for Synth v1 patch documents.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Read, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::{audio::StereoFrame, preset::ProgramAddress, ramp::Ramp, ump::RouteAddress};

use super::echo::{Echo, Mode};
use super::looper::Looper;
use super::ring::Ring;
use super::{DimensionChorus, SkyReverb};

const NODES: usize = 9;
const INPUT: usize = 0;
const MIXER: usize = 7;
const OUTPUT: usize = 8;
const RING_LATENCY: usize = 24;
const SILENCE: usize = NODES;
const MAX_PROGRAMS_PER_ROUTE: usize = 128;
type EffectPrograms = BTreeMap<String, GraphControls>;
const MAX_DOCUMENT_BYTES: u64 = 65_536;
const MAX_GRAPH_BUFFER_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NodeControls {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    time: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    gain: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mix: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    input_a: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    input_b: Option<f64>,
}

/// Fixed-size CC targets for one route. Captured without audio history.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(transparent)]
pub struct GraphControls([NodeControls; NODES]);

impl GraphControls {
    fn is_valid(&self) -> bool {
        self.0.iter().enumerate().all(|(node, values)| {
            let unit = [values.time, values.mix, values.input_a, values.input_b];
            unit.into_iter()
                .flatten()
                .all(|value| (0.0..=1.0).contains(&value))
                && values.gain.is_none_or(|value| (0.0..=2.0).contains(&value))
                && match node {
                    MIXER => values.time.is_none() && values.gain.is_none() && values.mix.is_none(),
                    1..=6 => values.input_a.is_none() && values.input_b.is_none(),
                    _ => *values == NodeControls::default(),
                }
        })
    }

    /// Atomically update this route in the loaded JSON, retaining other fields.
    pub fn save(
        self,
        path: &Path,
        address: RouteAddress,
        program: Option<ProgramAddress>,
        loaded: &[u8],
    ) -> io::Result<Vec<u8>> {
        let mut json: serde_json::Value = serde_json::from_slice(loaded)?;
        let routes = json
            .as_object_mut()
            .ok_or_else(|| invalid("expected a graph object"))?
            .entry(if program.is_some() {
                "effectPrograms"
            } else {
                "routeControls"
            })
            .or_insert_with(|| serde_json::json!({}));
        let routes = routes
            .as_object_mut()
            .ok_or_else(|| invalid("expected a routeControls object"))?;
        let key = route_key(address);
        if let Some(program) = program {
            let slots = routes
                .entry(key)
                .or_insert_with(|| serde_json::json!({}))
                .as_object_mut()
                .ok_or_else(|| invalid("expected an effect program object"))?;
            let slot = program_key(program);
            if slots.len() >= MAX_PROGRAMS_PER_ROUTE && !slots.contains_key(&slot) {
                return Err(invalid("effect program limit reached for this route"));
            }
            slots.insert(slot, serde_json::to_value(self)?);
        } else {
            let mut previous: GraphControls = routes
                .get(&key)
                .cloned()
                .map(serde_json::from_value)
                .transpose()?
                .unwrap_or_default();
            for (previous, current) in previous.0.iter_mut().zip(self.0) {
                previous.time = current.time.or(previous.time);
                previous.gain = current.gain.or(previous.gain);
                previous.mix = current.mix.or(previous.mix);
                previous.input_a = current.input_a.or(previous.input_a);
                previous.input_b = current.input_b.or(previous.input_b);
            }
            routes.insert(key, serde_json::to_value(previous)?);
        }
        write_graph(path, loaded, &json)
    }
}

pub const MAX_EFFECT_IMPORT_BYTES: usize = MAX_DOCUMENT_BYTES as usize;

#[derive(Clone, Copy, Default)]
pub struct ImportOptions {
    pub dry_run: bool,
    pub skip_duplicates: bool,
    pub remap_duplicates: bool,
}

#[derive(Clone, Copy, Serialize)]
pub struct ImportSlot {
    bank_number: u16,
    program_number: u8,
}

impl ImportSlot {
    fn new((bank_number, program_number): (u16, u8)) -> Self {
        Self {
            bank_number,
            program_number,
        }
    }

    fn address(self) -> ProgramAddress {
        ProgramAddress {
            bank: self.bank_number,
            program: self.program_number,
        }
    }
}

#[derive(Serialize)]
pub struct ImportRemap {
    entry_index: usize,
    from: ImportSlot,
    to: ImportSlot,
}

#[derive(Serialize)]
pub struct UnassignedImport {
    entry_index: usize,
    from: ImportSlot,
}

#[derive(Serialize)]
pub struct ImportReport {
    pub duplicates: Vec<ImportSlot>,
    pub remapped: Vec<ImportRemap>,
    pub unassigned: Vec<UnassignedImport>,
    pub candidates: usize,
    pub addable: usize,
    pub limit_exceeded: bool,
}

pub enum ImportOutcome {
    Preview(ImportReport),
    Conflict(ImportReport),
    Limit(ImportReport),
    Applied(Vec<u8>, Vec<(ProgramAddress, GraphControls)>, ImportReport),
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProgramArchive {
    version: u32,
    programs: Vec<ArchivedProgram>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ArchivedProgram {
    bank_number: u16,
    program_number: u8,
    name: Option<String>,
    controls: GraphControls,
}

impl EffectGraph {
    pub fn export_programs(&self, address: RouteAddress) -> String {
        let programs = self.effect_programs.get(&route_key(address));
        let mut programs: Vec<_> = programs
            .into_iter()
            .flatten()
            .map(|(key, controls)| {
                let slot = parse_program(key).expect("validated effect program");
                ArchivedProgram {
                    bank_number: slot.bank,
                    program_number: slot.program,
                    name: self.program_name(address, slot).map(str::to_owned),
                    controls: *controls,
                }
            })
            .collect();
        programs.sort_unstable_by_key(|program| (program.bank_number, program.program_number));
        serde_json::to_string(&ProgramArchive {
            version: 1,
            programs,
        })
        .expect("validated program archive")
    }

    pub fn import_programs(
        path: &Path,
        address: RouteAddress,
        archive: &[u8],
        loaded: &[u8],
        options: ImportOptions,
    ) -> io::Result<ImportOutcome> {
        if options.skip_duplicates && options.remap_duplicates {
            return Err(invalid("choose one duplicate policy"));
        }
        if archive.len() > MAX_EFFECT_IMPORT_BYTES {
            return Err(invalid("effect preset archive exceeds 64 KiB"));
        }
        let archive: ProgramArchive =
            serde_json::from_slice(archive).map_err(|error| invalid(error.to_string()))?;
        if archive.version != 1 || archive.programs.len() > MAX_PROGRAMS_PER_ROUTE {
            return Err(invalid("invalid effect preset archive version or count"));
        }
        let mut json: serde_json::Value = serde_json::from_slice(loaded)?;
        let route = route_key(address);
        let slots = json
            .as_object_mut()
            .ok_or_else(|| invalid("expected a graph object"))?
            .entry("effectPrograms")
            .or_insert_with(|| serde_json::json!({}))
            .as_object_mut()
            .ok_or_else(|| invalid("expected effect programs"))?
            .entry(route.clone())
            .or_insert_with(|| serde_json::json!({}))
            .as_object_mut()
            .ok_or_else(|| invalid("expected effect program route"))?;
        let mut occupied: BTreeSet<_> = slots
            .keys()
            .filter_map(|key| parse_program(key).map(|address| (address.bank, address.program)))
            .collect();
        let mut duplicates = BTreeSet::new();
        let mut assignments = Vec::with_capacity(archive.programs.len());
        for entry in &archive.programs {
            if entry.bank_number >= 16_384
                || entry.program_number >= 128
                || !entry.controls.is_valid()
                || entry
                    .name
                    .as_ref()
                    .is_some_and(|name| !Self::valid_program_name(name))
            {
                return Err(invalid("invalid entry in effect preset archive"));
            }
            let key = (entry.bank_number, entry.program_number);
            // Reserve every original free address before looking for remap targets.
            if occupied.insert(key) {
                assignments.push(Some(ImportSlot::new(key)));
            } else {
                duplicates.insert(key);
                assignments.push(None);
            }
        }
        let mut remapped = Vec::new();
        let mut unassigned = Vec::new();
        for (entry_index, (entry, assignment)) in
            archive.programs.iter().zip(&mut assignments).enumerate()
        {
            let original = (entry.bank_number, entry.program_number);
            if options.remap_duplicates {
                if assignment.is_none() {
                    let from = ImportSlot::new(original);
                    if let Some(free) = (0..128)
                        .map(|number| (entry.bank_number, number))
                        .find(|slot| occupied.insert(*slot))
                    {
                        let to = ImportSlot::new(free);
                        *assignment = Some(to);
                        remapped.push(ImportRemap {
                            entry_index,
                            from,
                            to,
                        });
                    } else {
                        unassigned.push(UnassignedImport { entry_index, from });
                    }
                }
            } else if duplicates.contains(&original) {
                *assignment = None;
            }
        }
        let candidates = assignments.iter().flatten().count();
        let mut report = ImportReport {
            duplicates: duplicates.into_iter().map(ImportSlot::new).collect(),
            remapped,
            unassigned,
            candidates,
            addable: candidates,
            limit_exceeded: false,
        };
        let mut updates = Vec::with_capacity(candidates);
        let mut encoded = None;
        if !report.unassigned.is_empty() || slots.len() + candidates > MAX_PROGRAMS_PER_ROUTE {
            report.limit_exceeded = true;
        } else if candidates != 0 {
            let mut names = Vec::new();
            for (entry, assignment) in archive.programs.into_iter().zip(assignments) {
                let Some(slot) = assignment.map(ImportSlot::address) else {
                    continue;
                };
                let key = program_key(slot);
                slots.insert(key.clone(), serde_json::to_value(entry.controls)?);
                if let Some(name) = entry.name {
                    names.push((key, name));
                }
                updates.push((slot, entry.controls));
            }
            for (key, name) in names {
                set_program_name(&mut json, route.clone(), key, &name)?;
            }
            let bytes = encode_graph(&json)?;
            report.limit_exceeded = bytes.len() as u64 > MAX_DOCUMENT_BYTES;
            encoded = Some(bytes);
        }
        if report.limit_exceeded {
            report.addable = 0;
        }
        if options.dry_run {
            return Ok(ImportOutcome::Preview(report));
        }
        if !options.skip_duplicates && !options.remap_duplicates && !report.duplicates.is_empty() {
            return Ok(ImportOutcome::Conflict(report));
        }
        if report.limit_exceeded {
            return Ok(ImportOutcome::Limit(report));
        }
        let bytes = match encoded {
            Some(bytes) => persist_graph(path, loaded, bytes)?,
            None => loaded.to_vec(),
        };
        Ok(ImportOutcome::Applied(bytes, updates, report))
    }

    /// Update display metadata without changing the stored control values.
    pub fn rename_program(
        path: &Path,
        address: RouteAddress,
        program: ProgramAddress,
        name: &str,
        loaded: &[u8],
    ) -> io::Result<Option<Vec<u8>>> {
        if !Self::valid_program_name(name) {
            return Err(invalid("invalid effect program name"));
        }
        let mut json: serde_json::Value = serde_json::from_slice(loaded)?;
        let route = route_key(address);
        let slot = program_key(program);
        if json
            .get("effectPrograms")
            .and_then(|routes| routes.get(&route))
            .and_then(|slots| slots.get(&slot))
            .is_none()
        {
            return Ok(None);
        }
        set_program_name(&mut json, route, slot, name)?;
        write_graph(path, loaded, &json).map(Some)
    }

    pub fn valid_program_name(name: &str) -> bool {
        !name.trim().is_empty() && name.len() <= 128 && !name.chars().any(char::is_control)
    }

    pub fn program_name(&self, route: RouteAddress, address: ProgramAddress) -> Option<&str> {
        self.effect_program_names
            .get(&route_key(route))?
            .get(&program_key(address))
            .map(String::as_str)
    }

    /// Copy a stored slot to a new address, optionally removing the source in the same write.
    pub fn transfer_program(
        path: &Path,
        source: (RouteAddress, ProgramAddress),
        destination: (RouteAddress, ProgramAddress),
        moving: bool,
        loaded: &[u8],
    ) -> io::Result<Option<(Vec<u8>, GraphControls)>> {
        let mut json: serde_json::Value = serde_json::from_slice(loaded)?;
        let Some(routes) = json
            .get_mut("effectPrograms")
            .and_then(serde_json::Value::as_object_mut)
        else {
            return Ok(None);
        };
        let source_route = route_key(source.0);
        let source_program = program_key(source.1);
        let Some(value) = routes
            .get(&source_route)
            .and_then(|slots| slots.get(&source_program))
            .cloned()
        else {
            return Ok(None);
        };
        let mut controls: GraphControls = serde_json::from_value(value)?;
        let graph = Self::decode(loaded)?;
        let route_defaults = graph
            .route_controls
            .get(&source_route)
            .copied()
            .unwrap_or_default();
        for kind in 1..OUTPUT {
            let settings = &graph.settings[kind];
            if (kind == MIXER || settings.enabled)
                && graph.steps.iter().any(|step| step.node == kind)
            {
                let defaults = route_defaults.0[kind].with_defaults(node_defaults(kind, settings));
                controls.0[kind] = controls.0[kind].with_defaults(defaults);
            }
        }
        let destination_route = route_key(destination.0);
        let destination_program = program_key(destination.1);
        let slots = routes
            .entry(destination_route.clone())
            .or_insert_with(|| serde_json::json!({}))
            .as_object_mut()
            .ok_or_else(|| invalid("expected an effect program object"))?;
        if slots.contains_key(&destination_program) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "destination effect program exists",
            ));
        }
        if slots.len() >= MAX_PROGRAMS_PER_ROUTE && !(moving && source_route == destination_route) {
            return Err(invalid(
                "effect program limit reached for destination route",
            ));
        }
        slots.insert(destination_program.clone(), serde_json::to_value(controls)?);
        if moving {
            if let Some(slots) = routes
                .get_mut(&source_route)
                .and_then(serde_json::Value::as_object_mut)
            {
                slots.remove(&source_program);
            }
        }
        if let Some(name) = graph.program_name(source.0, source.1) {
            set_program_name(&mut json, destination_route, destination_program, name)?;
            if moving {
                remove_program_name(&mut json, &source_route, &source_program);
            }
        }
        write_graph(path, loaded, &json).map(|bytes| Some((bytes, controls)))
    }

    /// Remove one saved slot and retain the rest of the loaded document.
    pub fn delete_program(
        path: &Path,
        address: RouteAddress,
        program: ProgramAddress,
        loaded: &[u8],
    ) -> io::Result<Option<Vec<u8>>> {
        let mut json: serde_json::Value = serde_json::from_slice(loaded)?;
        let route = route_key(address);
        let Some(slots) = json
            .get_mut("effectPrograms")
            .and_then(|programs| programs.get_mut(&route))
            .and_then(serde_json::Value::as_object_mut)
        else {
            return Ok(None);
        };
        if slots.remove(&program_key(program)).is_none() {
            return Ok(None);
        }
        remove_program_name(&mut json, &route, &program_key(program));
        write_graph(path, loaded, &json).map(Some)
    }
}

fn set_program_name(
    json: &mut serde_json::Value,
    route: String,
    slot: String,
    name: &str,
) -> io::Result<()> {
    let names = json
        .as_object_mut()
        .ok_or_else(|| invalid("expected a graph object"))?
        .entry("effectProgramNames")
        .or_insert_with(|| serde_json::json!({}))
        .as_object_mut()
        .ok_or_else(|| invalid("expected an effect program names object"))?;
    let slots = names
        .entry(route)
        .or_insert_with(|| serde_json::json!({}))
        .as_object_mut()
        .ok_or_else(|| invalid("expected an effect program names route"))?;
    slots.insert(slot, serde_json::Value::String(name.into()));
    Ok(())
}

fn remove_program_name(json: &mut serde_json::Value, route: &str, slot: &str) {
    if let Some(routes) = json
        .get_mut("effectProgramNames")
        .and_then(serde_json::Value::as_object_mut)
    {
        if let Some(slots) = routes
            .get_mut(route)
            .and_then(serde_json::Value::as_object_mut)
        {
            slots.remove(slot);
            if slots.is_empty() {
                routes.remove(route);
            }
        }
    }
}

fn encode_graph(json: &serde_json::Value) -> io::Result<Vec<u8>> {
    let mut encoded = serde_json::to_vec_pretty(json)?;
    if encoded.len() as u64 >= MAX_DOCUMENT_BYTES {
        encoded = serde_json::to_vec(json)?;
    }
    encoded.push(b'\n');
    Ok(encoded)
}

fn write_graph(path: &Path, loaded: &[u8], json: &serde_json::Value) -> io::Result<Vec<u8>> {
    persist_graph(path, loaded, encode_graph(json)?)
}

fn persist_graph(path: &Path, loaded: &[u8], encoded: Vec<u8>) -> io::Result<Vec<u8>> {
    if encoded.len() as u64 > MAX_DOCUMENT_BYTES {
        return Err(invalid("effect graph exceeds 64 KiB"));
    }
    let directory = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
    temporary.write_all(&encoded)?;
    temporary.as_file().sync_all()?;
    match EffectGraph::read(path) {
        Ok(disk) if disk == loaded => {}
        Err(error)
            if !matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::InvalidData
            ) =>
        {
            return Err(error);
        }
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "effect graph changed on disk; reload it before writing",
            ));
        }
    }
    temporary.persist(path)?;
    Ok(encoded)
}

fn route_key(address: RouteAddress) -> String {
    format!("{}:{}", address.group(), address.channel() + 1)
}

fn program_key(address: ProgramAddress) -> String {
    format!("{}:{}", address.bank, address.program)
}

fn parse_program(key: &str) -> Option<ProgramAddress> {
    let (bank, program) = key.split_once(':')?;
    let address = ProgramAddress {
        bank: bank.parse().ok()?,
        program: program.parse().ok()?,
    };
    (address.bank < 16_384 && address.program < 128 && key == program_key(address))
        .then_some(address)
}

fn slot_id(address: ProgramAddress) -> u32 {
    u32::from(address.bank) * 128 + u32::from(address.program)
}

fn valid_route_key(key: &str) -> bool {
    key.split_once(':')
        .and_then(|(group, channel)| {
            RouteAddress::new(
                group.parse().ok()?,
                channel.parse::<u8>().ok()?.checked_sub(1)?,
            )
        })
        .is_some_and(|address| key == route_key(address))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Document {
    version: u32,
    nodes: Vec<Node>,
    edges: Vec<Edge>,
    #[serde(default)]
    route_controls: BTreeMap<String, GraphControls>,
    #[serde(default)]
    effect_programs: BTreeMap<String, EffectPrograms>,
    #[serde(default)]
    effect_program_names: BTreeMap<String, BTreeMap<String, String>>,
}

#[derive(Deserialize)]
struct Node {
    kind: usize,
    settings: Settings,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Settings {
    enabled: bool,
    mode: u8,
    values: Vec<f32>,
    #[serde(default)]
    reverse: bool,
    #[serde(default)]
    half_speed: bool,
}

#[derive(Deserialize)]
struct Edge {
    from: usize,
    to: usize,
    port: Port,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Port {
    In,
    A,
    B,
}

/// Immutable topology and validated parameters, shareable across render routes.
pub struct EffectGraph {
    settings: [Settings; NODES],
    steps: Vec<PlanStep>,
    route_controls: BTreeMap<String, GraphControls>,
    effect_programs: BTreeMap<String, EffectPrograms>,
    effect_program_names: BTreeMap<String, BTreeMap<String, String>>,
}

#[derive(Clone, Copy, PartialEq)]
struct PlanStep {
    node: usize,
    a: usize,
    b: usize,
    align_a: usize,
    align_b: usize,
}

impl EffectGraph {
    /// Reads and compiles a Synth v1 patch file before starting playback.
    pub fn load(path: &Path) -> io::Result<Self> {
        Self::decode(&Self::read(path)?)
    }

    pub fn read(path: &Path) -> io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        std::fs::File::open(path)?
            .take(MAX_DOCUMENT_BYTES + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_DOCUMENT_BYTES {
            return Err(invalid("effect graph exceeds 64 KiB"));
        }
        Ok(bytes)
    }

    pub fn decode(bytes: &[u8]) -> io::Result<Self> {
        let mut document: Document = serde_json::from_slice(bytes)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        document.nodes.sort_unstable_by_key(|node| node.kind);
        if document.version != 1 || document.nodes.len() != NODES {
            return Err(invalid("expected a version 1 effect graph with nine nodes"));
        }
        for (id, node) in document.nodes.iter().enumerate() {
            let modes = [1, 3, 4, 4, 4, 4, 3, 1, 1][id];
            let controls = [0, 5, 5, 5, 5, 5, 5, 2, 0][id];
            if node.kind != id
                || node.settings.mode >= modes
                || node.settings.values.len() != controls
                || !node
                    .settings
                    .values
                    .iter()
                    .all(|value| (0.0..=1.0).contains(value))
            {
                return Err(invalid(format!("invalid effect node {id} or settings")));
            }
        }

        for (key, controls) in &document.route_controls {
            if !valid_route_key(key) || !controls.is_valid() {
                return Err(invalid(format!("invalid saved controls for route {key}")));
            }
        }
        for (route, programs) in &document.effect_programs {
            if !valid_route_key(route)
                || programs.len() > MAX_PROGRAMS_PER_ROUTE
                || programs
                    .iter()
                    .any(|(key, controls)| parse_program(key).is_none() || !controls.is_valid())
            {
                return Err(invalid(format!(
                    "invalid saved effect programs for route {route}"
                )));
            }
        }

        for (route, names) in &document.effect_program_names {
            let programs = document.effect_programs.get(route);
            if !valid_route_key(route)
                || names.iter().any(|(slot, name)| {
                    !Self::valid_program_name(name)
                        || !programs.is_some_and(|programs| programs.contains_key(slot))
                })
            {
                return Err(invalid(format!(
                    "invalid effect program names for route {route}"
                )));
            }
        }

        let mut inputs = [[SILENCE; 2]; NODES];
        for edge in document.edges {
            let port = match (&edge.port, edge.to) {
                (Port::A, MIXER) => 0,
                (Port::B, MIXER) => 1,
                (Port::In, 1..=6 | OUTPUT) => 0,
                _ => return Err(invalid("invalid effect input port")),
            };
            if edge.from >= OUTPUT || inputs[edge.to][port] != SILENCE {
                return Err(invalid("invalid effect source or occupied input port"));
            }
            inputs[edge.to][port] = edge.from;
        }

        let mut visited = [false; NODES + 1];
        visited[SILENCE] = true;
        let mut sorted = Vec::with_capacity(NODES);
        for _ in 0..NODES {
            let id = (0..NODES)
                .find(|&id| !visited[id] && inputs[id].iter().all(|&parent| visited[parent]))
                .ok_or_else(|| invalid("effect graph contains a cycle"))?;
            visited[id] = true;
            sorted.push(id);
        }
        let mut needed = [false; NODES + 1];
        needed[OUTPUT] = true;
        for &id in sorted.iter().rev() {
            if needed[id] {
                for parent in inputs[id] {
                    needed[parent] = true;
                }
            }
        }
        let settings: [Settings; NODES] = document
            .nodes
            .into_iter()
            .map(|node| node.settings)
            .collect::<Vec<_>>()
            .try_into()
            .ok()
            .expect("validated node count");
        let mut latency = [0; NODES + 1];
        let mut steps = Vec::with_capacity(NODES - 1);
        for id in sorted.into_iter().filter(|&id| needed[id] && id != INPUT) {
            let [a, b] = inputs[id];
            let mut align_a = 0;
            let mut align_b = 0;
            latency[id] = latency[a];
            if id == MIXER && a != SILENCE && b != SILENCE {
                latency[id] = latency[a].max(latency[b]);
                align_a = latency[id] - latency[a];
                align_b = latency[id] - latency[b];
            } else if id == MIXER && a == SILENCE {
                latency[id] = latency[b];
            }
            if id == 5 && settings[id].enabled && a != SILENCE {
                latency[id] += RING_LATENCY;
            }
            steps.push(PlanStep {
                node: id,
                a,
                b,
                align_a,
                align_b,
            });
        }
        Ok(Self {
            settings,
            steps,
            route_controls: document.route_controls,
            effect_programs: document.effect_programs,
            effect_program_names: document.effect_program_names,
        })
    }

    /// Bounds aggregate graph history storage before opening playback streams.
    pub fn check_route_storage(&self, rate: u32, routes: usize) -> io::Result<()> {
        let seconds: f64 = self
            .steps
            .iter()
            .map(|step| {
                let settings = &self.settings[step.node];
                if !settings.enabled {
                    return 0.0;
                }
                // Upper bounds include delay interpolation and modulation headroom.
                match (step.node, settings.mode) {
                    (1, _) => 0.034,
                    (2, _) => 0.8,
                    (3, _) => 2.01,
                    (4, 3) => 12.0,
                    (4, 2) => 4.01,
                    (4, _) | (6, 2) => 2.01,
                    (6, _) => 0.034,
                    _ => 0.0,
                }
            })
            .sum();
        let estimate = (seconds * f64::from(rate) * size_of::<StereoFrame>() as f64).ceil() as u64;
        if estimate.saturating_mul(routes as u64) > MAX_GRAPH_BUFFER_BYTES {
            return Err(invalid(
                "effect graph exceeds the 256 MiB aggregate route buffer budget",
            ));
        }
        Ok(())
    }

    /// Describes the stored programs, using the same defaults as live recall.
    pub fn saved_programs(&self, address: RouteAddress, rate: u32) -> Vec<EffectStatus> {
        let key = route_key(address);
        let Some(programs) = self.effect_programs.get(&key) else {
            return Vec::new();
        };
        let mut nodes = NodeStatuses {
            rows: [NodeStatus::default(); OUTPUT - 1],
            len: 0,
        };
        let mut defaults = GraphControls::default();
        let route_defaults = self.route_controls.get(&key).copied().unwrap_or_default();
        for kind in 1..OUTPUT {
            let settings = &self.settings[kind];
            if (kind != MIXER && !settings.enabled)
                || !self.steps.iter().any(|step| step.node == kind)
            {
                continue;
            }
            defaults.0[kind] = route_defaults.0[kind].with_defaults(node_defaults(kind, settings));
            nodes.rows[nodes.len] = NodeStatus {
                kind,
                mode: settings.mode,
                ..NodeStatus::default()
            };
            nodes.len += 1;
        }
        let mut result = Vec::with_capacity(programs.len());
        for (key, controls) in programs {
            let program = parse_program(key).expect("validated effect program address");
            let mut nodes = nodes;
            for node in &mut nodes.rows[..nodes.len] {
                let values = controls.0[node.kind].with_defaults(defaults.0[node.kind]);
                node.gain = values.gain;
                node.mix = values.mix;
                node.input_a_gain = values.input_a;
                node.input_b_gain = values.input_b;
                node.delay_time_ms = values.time.and_then(|unit| match (node.kind, node.mode) {
                    (1, _) | (6, 0 | 1) => {
                        let (base, span) =
                            DimensionChorus::time_range(node.kind == 6, node.mode == 0);
                        Some(base + span * unit)
                    }
                    (2, _) => {
                        let rate = f64::from(rate);
                        Some((rate * 0.2 * unit).round() * 1_000.0 / rate)
                    }
                    (3, _) | (4, 0..=2) | (6, 2) => Some(25.0 + 1_975.0 * unit),
                    _ => None,
                });
            }
            result.push(EffectStatus {
                bank_number: Some(program.bank),
                program_number: Some(program.program),
                nodes,
            });
        }
        result.sort_unstable_by_key(|program| (program.bank_number, program.program_number));
        result
    }

    pub fn prepare_route(&self, rate: u32, address: RouteAddress) -> io::Result<EffectRack> {
        let mut rack = self.prepare(rate)?;
        if let Some(controls) = self.route_controls.get(&route_key(address)) {
            for step in &mut rack.steps {
                step.saved = controls.0[step.plan.node];
                step.apply_saved(step.saved, rack.smoothing);
            }
        }
        rack.defaults = rack.program_snapshot();
        if let Some(programs) = self.effect_programs.get(&route_key(address)) {
            for (key, controls) in programs {
                let address = parse_program(key).expect("validated effect program address");
                rack.register_program(address, *controls);
            }
        }
        Ok(rack)
    }

    /// Creates independent processor state with all delay and recording buffers allocated.
    pub fn prepare(&self, rate: u32) -> io::Result<EffectRack> {
        if !(44_100..=384_000).contains(&rate) {
            return Err(invalid(
                "effect graph requires a sample rate from 44100 to 384000 Hz",
            ));
        }
        let mut steps = Vec::with_capacity(self.steps.len());
        let mut source: [usize; NODES + 1] = std::array::from_fn(|id| id);
        for &plan in &self.steps {
            let settings = &self.settings[plan.node];
            let processor = match (plan.node, settings.enabled) {
                (MIXER, _) => Processor::Mixer(Mixer {
                    gains: [settings.values[0], settings.values[1]]
                        .map(|gain| Ramp::new(gain.into())),
                    a: Alignment::new(plan.align_a),
                    b: Alignment::new(plan.align_b),
                }),
                (OUTPUT, _) | (_, false) => Processor::Through,
                (node, true) => {
                    let values: [f32; 5] = settings
                        .values
                        .as_slice()
                        .try_into()
                        .expect("validated effect parameter count");
                    match (node, settings.mode) {
                        (1, _) => Processor::Chorus(DimensionChorus::from_graph(
                            rate,
                            false,
                            settings.mode,
                            values,
                        )?),
                        (2, _) => Processor::Reverb(Box::new(SkyReverb::from_graph(
                            rate,
                            settings.mode,
                            values,
                        )?)),
                        (3, mode) => Processor::Echo(Echo::new(
                            rate,
                            [Mode::Digital, Mode::Tape, Mode::Bucket, Mode::PingPong]
                                [mode as usize],
                            values,
                        )?),
                        (4, 3) => Processor::Loop(Looper::new(
                            rate,
                            values[4],
                            settings.reverse,
                            settings.half_speed,
                        )?),
                        (4, mode) => Processor::Echo(Echo::new(
                            rate,
                            [Mode::Digital, Mode::Tape, Mode::Reverse][mode as usize],
                            values,
                        )?),
                        (5, _) => Processor::Ring(Box::new(Ring::new(rate, settings.mode, values))),
                        (6, 2) => Processor::Echo(Echo::new(
                            rate,
                            Mode::Dynamic,
                            [values[0], values[3], values[2], values[1], values[4]],
                        )?),
                        (6, _) => Processor::Chorus(DimensionChorus::from_graph(
                            rate,
                            true,
                            settings.mode,
                            values,
                        )?),
                        _ => unreachable!(),
                    }
                }
            };
            let a = source[plan.a];
            let b = source[plan.b];
            if matches!(processor, Processor::Through) {
                source[plan.node] = a;
            } else {
                steps.push(Step {
                    plan: PlanStep { a, b, ..plan },
                    settings: NodeSettings {
                        mode: settings.mode,
                        values: std::array::from_fn(|i| {
                            settings.values.get(i).copied().unwrap_or(0.0)
                        }),
                        reverse: settings.reverse,
                        half_speed: settings.half_speed,
                    },
                    gain: Ramp::new(1.0),
                    mix_target: settings.values.get(4).copied().unwrap_or(0.0),
                    defaults: node_defaults(plan.node, settings),
                    processor,
                    saved: NodeControls::default(),
                    controls: NodeControls::default(),
                    return_gain: 0.0,
                    has_history: false,
                });
            }
        }
        let mut indices = [None; NODES];
        for (index, step) in steps.iter().enumerate() {
            indices[step.plan.node] = Some(index);
        }
        Ok(EffectRack {
            steps: steps.into_boxed_slice(),
            output: source[OUTPUT],
            indices,
            smoothing: rate.div_ceil(100),
            tail_remaining: 0,
            defaults: GraphControls::default(),
            active_program: None,
            program_keys: Vec::with_capacity(MAX_PROGRAMS_PER_ROUTE),
            program_values: Vec::with_capacity(MAX_PROGRAMS_PER_ROUTE),
            transport: [false; 3],
        })
    }
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

pub(super) fn buffer<T: Copy + Default>(frames: usize) -> io::Result<Vec<T>> {
    let mut buffer = Vec::new();
    buffer
        .try_reserve_exact(frames)
        .map_err(|error| io::Error::new(io::ErrorKind::OutOfMemory, error))?;
    buffer.resize(frames, T::default());
    Ok(buffer)
}

pub(super) fn blend(dry: StereoFrame, wet: StereoFrame, mix: f32) -> StereoFrame {
    [
        dry[0] + (wet[0] - dry[0]) * mix,
        dry[1] + (wet[1] - dry[1]) * mix,
    ]
}

struct Alignment {
    line: [StereoFrame; RING_LATENCY],
    length: usize,
    cursor: usize,
}

impl Alignment {
    fn new(length: usize) -> Self {
        Self {
            line: [[0.0; 2]; RING_LATENCY],
            length,
            cursor: 0,
        }
    }

    fn tick(&mut self, frame: StereoFrame) -> StereoFrame {
        if self.length == 0 {
            return frame;
        }
        let out = std::mem::replace(&mut self.line[self.cursor], frame);
        self.cursor += 1;
        if self.cursor == self.length {
            self.cursor = 0;
        }
        out
    }
}

struct Mixer {
    gains: [Ramp; 2],
    a: Alignment,
    b: Alignment,
}
enum Processor {
    Through,
    Chorus(DimensionChorus),
    Reverb(Box<SkyReverb>),
    Echo(Echo),
    Ring(Box<Ring>),
    Loop(Looper),
    Mixer(Mixer),
}
#[derive(Clone, Copy, PartialEq)]
struct NodeSettings {
    mode: u8,
    values: [f32; 5],
    reverse: bool,
    half_speed: bool,
}

impl NodeControls {
    fn with_defaults(self, defaults: Self) -> Self {
        Self {
            time: self.time.or(defaults.time),
            gain: self.gain.or(defaults.gain),
            mix: self.mix.or(defaults.mix),
            input_a: self.input_a.or(defaults.input_a),
            input_b: self.input_b.or(defaults.input_b),
        }
    }
}

fn node_defaults(kind: usize, settings: &Settings) -> NodeControls {
    let values = &settings.values;
    if kind == MIXER {
        return NodeControls {
            input_a: Some(values[0].into()),
            input_b: Some(values[1].into()),
            ..NodeControls::default()
        };
    }
    let time = match (kind, settings.mode) {
        (1, _) | (6, 0 | 1) => Some(f64::from(values[2])),
        (2, _) => Some(f64::from(values[1])),
        (3, _) | (4, 0..=2) | (6, 2) => {
            Some(((0.025 * 80_f64.powf(f64::from(values[0])) - 0.025) / 1.975).clamp(0.0, 1.0))
        }
        _ => None,
    };
    NodeControls {
        time,
        gain: Some(1.0),
        mix: Some(values[4].into()),
        ..NodeControls::default()
    }
}

struct Step {
    plan: PlanStep,
    processor: Processor,
    settings: NodeSettings,
    gain: Ramp,
    mix_target: f32,
    defaults: NodeControls,
    saved: NodeControls,
    controls: NodeControls,
    return_gain: f32,
    has_history: bool,
}

#[derive(Clone, Copy, Default, Serialize)]
struct NodeStatus {
    kind: usize,
    mode: u8,
    delay_time_ms: Option<f64>,
    gain: Option<f64>,
    mix: Option<f64>,
    input_a_gain: Option<f64>,
    input_b_gain: Option<f64>,
}

#[derive(Clone, Copy)]
struct NodeStatuses {
    rows: [NodeStatus; OUTPUT - 1],
    len: usize,
}

impl Serialize for NodeStatuses {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.rows[..self.len].serialize(serializer)
    }
}

/// Effect targets at a block boundary, before any remaining slew.
#[derive(Clone, Copy, Serialize)]
pub struct EffectStatus {
    bank_number: Option<u16>,
    program_number: Option<u8>,
    nodes: NodeStatuses,
}

impl EffectStatus {
    pub fn program_address(&self) -> Option<ProgramAddress> {
        Some(ProgramAddress {
            bank: self.bank_number?,
            program: self.program_number?,
        })
    }
}

/// A partial edit to an already prepared graph processor.
#[derive(Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EffectEdit {
    pub kind: u8,
    pub delay_time_ms: Option<f64>,
    pub gain: Option<f64>,
    pub mix: Option<f64>,
    pub input_a_gain: Option<f64>,
    pub input_b_gain: Option<f64>,
}

impl EffectEdit {
    pub fn is_valid(self) -> bool {
        (1..=7).contains(&self.kind)
            && [
                self.delay_time_ms,
                self.gain,
                self.mix,
                self.input_a_gain,
                self.input_b_gain,
            ]
            .iter()
            .any(Option::is_some)
            && self
                .delay_time_ms
                .is_none_or(|v| (0.0..=2_000.0).contains(&v))
            && self.gain.is_none_or(|v| (0.0..=2.0).contains(&v))
            && [self.mix, self.input_a_gain, self.input_b_gain]
                .into_iter()
                .flatten()
                .all(|v| (0.0..=1.0).contains(&v))
    }
}

#[derive(Clone, Copy)]
pub enum EffectEditError {
    NodeMissing,
    InvalidParameter,
}

pub struct EffectRack {
    steps: Box<[Step]>,
    output: usize,
    indices: [Option<usize>; NODES],
    smoothing: u32,
    tail_remaining: usize,
    defaults: GraphControls,
    active_program: Option<ProgramAddress>,
    program_keys: Vec<u32>,
    program_values: Vec<GraphControls>,
    transport: [bool; 3],
}

impl EffectRack {
    /// Prepared heap storage, including processor histories and preset slots.
    pub fn buffer_bytes(&self) -> usize {
        let histories: usize = self
            .steps
            .iter()
            .map(|step| match &step.processor {
                Processor::Chorus(effect) => effect.buffer_bytes(),
                Processor::Reverb(effect) => size_of::<SkyReverb>() + effect.buffer_bytes(),
                Processor::Echo(effect) => effect.buffer_bytes(),
                Processor::Loop(effect) => effect.buffer_bytes(),
                Processor::Ring(_) => size_of::<Ring>(),
                Processor::Mixer(_) | Processor::Through => 0,
            })
            .sum();
        histories
            + std::mem::size_of_val(&*self.steps)
            + self.program_keys.capacity() * size_of::<u32>()
            + self.program_values.capacity() * size_of::<GraphControls>()
    }

    pub fn apply_control(&mut self, number: u8, value: crate::midi::ControlValue) {
        let on = value.is_on();
        if let 102..=104 = number {
            let was_on = std::mem::replace(&mut self.transport[usize::from(number - 102)], on);
            if !on || was_on {
                return;
            }
        }
        let (node, control) = match number {
            20..=31 => (1 + (number - 20) / 3, (number - 20) % 3),
            85..=87 => (5, number - 85),
            109..=111 => (6, number - 109),
            91 => (2, 2),
            93 => (1, 2),
            102..=106 => (4, 3),
            107..=108 => (7, 4),
            _ => return,
        };
        let Some(index) = self.indices[usize::from(node)] else {
            return;
        };
        let step = &mut self.steps[index];
        let unit = value.unit();
        match control {
            0 => step.set_time(unit),
            1 => step.set_gain(1.0 + value.bipolar(), self.smoothing),
            2 => step.set_mix(unit),
            3 => {
                if let Processor::Loop(looper) = &mut step.processor {
                    looper.transport(number, on);
                }
            }
            4 => step.set_input(usize::from(number - 107), unit, self.smoothing),
            _ => unreachable!("graph control"),
        }
    }

    pub fn controls(&self) -> GraphControls {
        let mut controls = GraphControls::default();
        for step in &self.steps {
            controls.0[step.plan.node] = step.controls;
        }
        controls
    }

    pub fn program_snapshot(&self) -> GraphControls {
        let mut snapshot = GraphControls::default();
        for step in &self.steps {
            snapshot.0[step.plan.node] = step.controls.with_defaults(step.defaults);
        }
        snapshot
    }

    pub fn register_program(&mut self, address: ProgramAddress, controls: GraphControls) {
        let key = slot_id(address);
        if let Some(index) = self
            .program_keys
            .iter()
            .position(|&candidate| candidate == key)
        {
            self.program_values[index] = controls;
        } else if self.program_keys.len() < MAX_PROGRAMS_PER_ROUTE {
            self.program_keys.push(key);
            self.program_values.push(controls);
        }
    }

    /// Remove a callable slot without changing any processor targets or history.
    pub fn remove_program(&mut self, address: ProgramAddress) {
        let key = slot_id(address);
        if let Some(index) = self
            .program_keys
            .iter()
            .position(|&candidate| candidate == key)
        {
            self.program_keys.swap_remove(index);
            self.program_values.swap_remove(index);
        }
        if self
            .active_program
            .is_some_and(|program| slot_id(program) == key)
        {
            self.active_program = None;
        }
    }

    pub fn select_program(&mut self, address: ProgramAddress) -> bool {
        let Some(index) = self
            .program_keys
            .iter()
            .position(|&key| key == slot_id(address))
        else {
            return false;
        };
        let controls = self.program_values[index];
        self.active_program = Some(address);
        for step in &mut self.steps {
            let node = step.plan.node;
            step.apply_saved(
                controls.0[node].with_defaults(self.defaults.0[node]),
                self.smoothing,
            );
        }
        true
    }

    pub fn edit(&mut self, edit: EffectEdit) -> Result<(), EffectEditError> {
        if !edit.is_valid() {
            return Err(EffectEditError::InvalidParameter);
        }
        let index = self.indices[usize::from(edit.kind)].ok_or(EffectEditError::NodeMissing)?;
        let step = &mut self.steps[index];
        let mixer = matches!(step.processor, Processor::Mixer(_));
        if (mixer && (edit.gain.is_some() || edit.mix.is_some()))
            || (!mixer && (edit.input_a_gain.is_some() || edit.input_b_gain.is_some()))
        {
            return Err(EffectEditError::InvalidParameter);
        }
        let time = if let Some(ms) = edit.delay_time_ms {
            let unit = match &step.processor {
                Processor::Chorus(effect) => effect.time_unit(ms),
                Processor::Echo(_) if (25.0..=2_000.0).contains(&ms) => Some((ms - 25.0) / 1_975.0),
                Processor::Reverb(_) if (0.0..=200.0).contains(&ms) => Some(ms / 200.0),
                _ => None,
            }
            .ok_or(EffectEditError::InvalidParameter)?;
            Some(unit)
        } else {
            None
        };
        step.apply_saved(
            NodeControls {
                time,
                gain: edit.gain,
                mix: edit.mix,
                input_a: edit.input_a_gain,
                input_b: edit.input_b_gain,
            },
            self.smoothing,
        );
        Ok(())
    }

    pub fn status(&self) -> EffectStatus {
        let mut nodes = NodeStatuses {
            rows: [NodeStatus::default(); OUTPUT - 1],
            len: 0,
        };
        for index in self.indices.iter().flatten() {
            let step = &self.steps[*index];
            let delay_time_ms = match &step.processor {
                Processor::Chorus(effect) => effect.delay_time_ms(),
                Processor::Echo(effect) => effect.delay_time_ms(),
                Processor::Reverb(effect) => effect.delay_time_ms(),
                _ => None,
            };
            let (gain, mix, input_a_gain, input_b_gain) = match &step.processor {
                Processor::Mixer(mixer) => (
                    None,
                    None,
                    Some(mixer.gains[0].target),
                    Some(mixer.gains[1].target),
                ),
                _ => (
                    Some(step.gain.target),
                    step.controls.mix.or(step.defaults.mix),
                    None,
                    None,
                ),
            };
            nodes.rows[nodes.len] = NodeStatus {
                kind: step.plan.node,
                mode: step.settings.mode,
                delay_time_ms,
                gain,
                mix,
                input_a_gain,
                input_b_gain,
            };
            nodes.len += 1;
        }
        EffectStatus {
            bank_number: self.active_program.map(|address| address.bank),
            program_number: self.active_program.map(|address| address.program),
            nodes,
        }
    }

    fn update_return_gains(&mut self) {
        let mut gains = [0.0f32; NODES + 1];
        gains[self.output] = 1.0;
        for step in self.steps.iter_mut().rev() {
            let gain = gains[step.plan.node] * step.gain.value as f32;
            step.return_gain = gain;
            match &step.processor {
                Processor::Mixer(mixer) => {
                    gains[step.plan.a] += gain * mixer.gains[0].value as f32;
                    gains[step.plan.b] += gain * mixer.gains[1].value as f32;
                }
                Processor::Loop(_) => gains[step.plan.a] += gain,
                _ => gains[step.plan.a] += gain * (1.0 - step.mix_target),
            }
        }
    }

    /// Keep processor state for compatible nodes and apply prepared targets.
    pub fn inherit(&mut self, previous: &mut Self, rate: u32) -> bool {
        self.transport = previous.transport;
        previous.update_return_gains();
        let mut identical = [false; NODES + 1];
        identical[INPUT] = true;
        identical[SILENCE] = true;
        let mut reused = 0;
        for next in &mut self.steps {
            let plan = next.plan;
            if !identical[plan.a] || !identical[plan.b] {
                continue;
            }
            let Some(index) = previous.indices[plan.node] else {
                continue;
            };
            let old = &mut previous.steps[index];
            if old.plan != plan || old.settings.mode != next.settings.mode {
                continue;
            }
            old.reconfigure(next, self.smoothing);
            next.mix_target = old.mix_target;
            next.gain = old.gain;
            next.controls = old.controls;
            std::mem::swap(&mut next.processor, &mut old.processor);
            std::mem::swap(&mut next.has_history, &mut old.has_history);
            old.return_gain = 0.0;
            identical[plan.node] = true;
            reused += 1;
        }
        if previous.steps.iter().any(Step::has_tail) {
            previous.tail_remaining = rate as usize * 4;
        }
        let topology_changed = self.output != previous.output
            || reused != self.steps.len()
            || reused != previous.steps.len();
        if !topology_changed {
            self.active_program = previous
                .active_program
                .filter(|&address| self.program_keys.contains(&slot_id(address)));
        }
        topology_changed
    }

    pub fn has_tail(&self) -> bool {
        self.tail_remaining != 0
    }

    /// Mix only the wet returns of removed processors, with zero input.
    pub fn mix_tail(&mut self, frames: &mut [StereoFrame], rate: u32) {
        let count = frames.len().min(self.tail_remaining);
        if count == 0 {
            return;
        }
        let fade = rate as f32;
        // Batch tail-only processing in bounded stack storage. No old graph
        // traversal, oscillator/looper work, or heap access for scratch storage.
        let mut scratch = [[0.0; 2]; 64];
        for step in self.steps.iter_mut().filter(|step| step.has_tail()) {
            for (chunk, output) in frames[..count].chunks_mut(scratch.len()).enumerate() {
                let wet = &mut scratch[..output.len()];
                wet.fill([0.0; 2]);
                match &mut step.processor {
                    Processor::Reverb(effect) => effect.process(wet),
                    Processor::Echo(effect) => {
                        for sample in wet.iter_mut() {
                            *sample = effect.process([0.0; 2]);
                        }
                    }
                    Processor::Chorus(effect) => effect.process(wet),
                    _ => unreachable!("tail-capable processor"),
                }
                let remaining = self.tail_remaining - chunk * 64;
                for (i, (out, wet)) in output.iter_mut().zip(wet.iter()).enumerate() {
                    let gain = step.return_gain * ((remaining - i - 1) as f32 / fade).min(1.0);
                    for (out, wet) in out.iter_mut().zip(wet) {
                        if wet.is_finite() {
                            *out += gain * wet;
                        }
                    }
                }
            }
        }
        self.tail_remaining -= count;
    }

    pub fn stop_tail(&mut self) {
        self.tail_remaining = 0;
    }

    pub fn release_controls(&mut self) {
        self.transport.fill(false);
    }

    pub fn reset(&mut self) {
        self.stop_tail();
        self.release_controls();
        for step in &mut self.steps {
            step.has_history = false;
            match &mut step.processor {
                Processor::Through => {}
                Processor::Chorus(effect) => effect.reset(),
                Processor::Reverb(effect) => effect.reset(),
                Processor::Echo(effect) => effect.reset(),
                Processor::Ring(effect) => effect.reset(),
                Processor::Loop(effect) => effect.reset(),
                Processor::Mixer(mixer) => {
                    mixer.a = Alignment::new(step.plan.align_a);
                    mixer.b = Alignment::new(step.plan.align_b);
                }
            }
        }
    }

    pub fn is_passthrough(&self) -> bool {
        self.output == INPUT && self.steps.is_empty()
    }

    /// Processes a stereo slice without graph traversal, allocation or synchronization.
    pub fn process(&mut self, frames: &mut [StereoFrame]) {
        if self.is_passthrough() {
            return;
        }
        let mut values = [[0.0; 2]; NODES + 1];
        for frame in frames {
            values[INPUT] = *frame;
            for step in &mut self.steps {
                let mut a = values[step.plan.a];
                step.has_history |= a != [0.0; 2];
                let mut output = match &mut step.processor {
                    Processor::Through => a,
                    Processor::Chorus(effect) => {
                        effect.process(std::slice::from_mut(&mut a));
                        a
                    }
                    Processor::Reverb(effect) => {
                        effect.process(std::slice::from_mut(&mut a));
                        a
                    }
                    Processor::Echo(effect) => effect.process(a),
                    Processor::Ring(effect) => effect.process(a),
                    Processor::Loop(effect) => effect.process(a),
                    Processor::Mixer(mixer) => {
                        let a = mixer.a.tick(a);
                        let b = mixer.b.tick(values[step.plan.b]);
                        let [x, y] = mixer.gains.each_mut().map(|gain| gain.tick() as f32);
                        [x * a[0] + y * b[0], x * a[1] + y * b[1]]
                    }
                };
                let gain = step.gain.tick() as f32;
                if gain != 1.0 {
                    output = output.map(|sample| sample * gain);
                }
                values[step.plan.node] = output;
            }
            *frame =
                values[self.output].map(|sample| if sample.is_finite() { sample } else { 0.0 });
        }
    }
}

impl Step {
    fn reconfigure(&mut self, next: &Self, smoothing: u32) {
        if self.settings == next.settings && self.saved == next.saved {
            return;
        }
        let old = self.settings.values;
        let new = next.settings.values;
        let saved_time_changed = self.saved.time != next.saved.time;
        let time_changed = saved_time_changed
            || match self.processor {
                Processor::Chorus(_) => old[1..3] != new[1..3],
                Processor::Reverb(_) => old[1] != new[1],
                Processor::Echo(_) => old[0] != new[0],
                _ => false,
            };
        let mix_changed = self.saved.mix != next.saved.mix || old[4] != new[4];
        match (&mut self.processor, &next.processor) {
            (Processor::Chorus(current), Processor::Chorus(next)) => {
                current.retarget(next, time_changed, mix_changed)
            }
            (Processor::Reverb(current), Processor::Reverb(next)) => {
                current.retarget(next, time_changed, mix_changed)
            }
            (Processor::Echo(current), Processor::Echo(next)) => {
                current.retarget(next, time_changed, mix_changed)
            }
            (Processor::Ring(current), Processor::Ring(next)) => {
                current.retarget(next, mix_changed)
            }
            (Processor::Loop(current), Processor::Loop(prepared)) => current.retarget(
                prepared,
                mix_changed,
                self.settings.reverse != next.settings.reverse,
                self.settings.half_speed != next.settings.half_speed,
            ),
            (Processor::Mixer(current), Processor::Mixer(prepared)) => {
                if self.saved.input_a != next.saved.input_a || old[0] != new[0] {
                    current.gains[0].set(prepared.gains[0].target, smoothing);
                    self.controls.input_a = next.saved.input_a;
                }
                if self.saved.input_b != next.saved.input_b || old[1] != new[1] {
                    current.gains[1].set(prepared.gains[1].target, smoothing);
                    self.controls.input_b = next.saved.input_b;
                }
            }
            _ => unreachable!("matching node and mode"),
        }
        if time_changed {
            self.controls.time = next.controls.time;
        }
        if mix_changed {
            self.controls.mix = next.controls.mix;
            self.mix_target = next.mix_target;
        }
        if self.saved.gain != next.saved.gain {
            self.gain.set(next.gain.target, smoothing);
            self.controls.gain = next.controls.gain;
        }
    }

    fn set_time(&mut self, unit: f64) {
        match &mut self.processor {
            Processor::Chorus(effect) => effect.set_time(unit),
            Processor::Reverb(effect) => effect.set_time(unit),
            Processor::Echo(effect) => effect.set_time(unit),
            _ => return,
        }
        self.controls.time = Some(unit);
    }

    fn set_gain(&mut self, gain: f64, smoothing: u32) {
        self.gain.set(gain, smoothing);
        self.controls.gain = Some(gain);
    }

    fn set_mix(&mut self, unit: f64) {
        match &mut self.processor {
            Processor::Chorus(effect) => {
                effect.set_mix(unit);
            }
            Processor::Reverb(effect) => {
                effect.set_mix(unit);
            }
            Processor::Echo(effect) => effect.set_mix(unit),
            Processor::Ring(effect) => effect.set_mix(unit),
            Processor::Loop(effect) => effect.set_mix(unit),
            _ => return,
        }
        self.mix_target = unit as f32;
        self.controls.mix = Some(unit);
    }

    fn set_input(&mut self, input: usize, gain: f64, smoothing: u32) {
        if let Processor::Mixer(mixer) = &mut self.processor {
            mixer.gains[input].set(gain, smoothing);
            if input == 0 {
                self.controls.input_a = Some(gain);
            } else {
                self.controls.input_b = Some(gain);
            }
        }
    }

    fn apply_saved(&mut self, values: NodeControls, smoothing: u32) {
        if let Some(value) = values.time {
            self.set_time(value);
        }
        if let Some(value) = values.gain {
            self.set_gain(value, smoothing);
        }
        if let Some(value) = values.mix {
            self.set_mix(value);
        }
        if let Some(value) = values.input_a {
            self.set_input(0, value, smoothing);
        }
        if let Some(value) = values.input_b {
            self.set_input(1, value, smoothing);
        }
    }

    fn has_tail(&self) -> bool {
        self.return_gain > 0.0
            && self.has_history
            && matches!(
                self.processor,
                Processor::Chorus(_) | Processor::Echo(_) | Processor::Reverb(_)
            )
    }
}
