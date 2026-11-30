//! Prepare, save, and retire effect graphs off the playback thread.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use raspberry_pi_synth::effects::{EffectGraph, EffectRack, GraphControls};
use raspberry_pi_synth::{preset::ProgramAddress, ump::RouteAddress};
use rtrb::{Consumer, Producer, RingBuffer};
use signal_hook::SigId;

pub struct Generation {
    pub revision: u64,
    pub racks: Vec<Option<EffectRack>>,
}

#[derive(Clone, Copy)]
pub enum GraphMutation {
    Save {
        controls: GraphControls,
        program: Option<ProgramAddress>,
    },
    Delete(ProgramAddress),
    Transfer(ProgramTransfer),
}

#[derive(Clone, Copy)]
pub struct ProgramTransfer {
    pub source: ProgramAddress,
    pub destination: (RouteAddress, ProgramAddress),
    pub moving: bool,
}

#[derive(Clone, Copy)]
pub struct GraphSave {
    pub revision: u64,
    pub address: RouteAddress,
    pub operation: GraphMutation,
    pub command_id: Option<u64>,
}

pub struct GraphSaveResult {
    pub save: GraphSave,
    pub outcome: GraphWriteOutcome,
}

#[derive(Clone, Copy)]
pub enum GraphWriteOutcome {
    Written,
    Transferred(GraphControls),
    Conflict,
    Missing,
    Failed,
}

/// Shared only by the loader and HTTP threads. The renderer never reads it.
#[derive(Clone)]
pub struct ProgramCatalog {
    rows: Arc<Mutex<Vec<Option<Arc<CatalogRoute>>>>>,
    names: mpsc::SyncSender<RenameRequest>,
}

pub struct CatalogRoute {
    body: Arc<str>,
    names: BTreeMap<(u16, u8), Arc<str>>,
    entries: Vec<CatalogProgram>,
}

struct CatalogProgram {
    address: ProgramAddress,
    search_name: Option<String>,
    json: serde_json::Value,
}

#[derive(Default)]
pub struct ProgramQuery {
    pub bank: Option<u16>,
    pub program: Option<u8>,
    pub name: Option<String>,
    pub sort: Option<ProgramSort>,
    pub order: Option<SortOrder>,
    pub page: Option<usize>,
    pub page_size: Option<usize>,
}

#[derive(Clone, Copy, Default)]
pub enum ProgramSort {
    Name,
    #[default]
    Bank,
    Number,
}

#[derive(Clone, Copy, Default)]
pub enum SortOrder {
    #[default]
    Ascending,
    Descending,
}

impl SortOrder {
    fn apply(self, comparison: std::cmp::Ordering) -> std::cmp::Ordering {
        match self {
            Self::Ascending => comparison,
            Self::Descending => comparison.reverse(),
        }
    }
}

impl CatalogRoute {
    pub fn list(&self, route: RouteAddress, query: &ProgramQuery) -> String {
        let paginated = query.page.is_some() || query.page_size.is_some();
        let sort = query.sort.unwrap_or_default();
        let order = query.order.unwrap_or_default();
        // The loader already caches ascending bank and program order.
        let preordered = matches!((sort, order), (ProgramSort::Bank, SortOrder::Ascending));
        if preordered
            && !paginated
            && query.bank.is_none()
            && query.program.is_none()
            && query.name.is_none()
        {
            return self.body.to_string();
        }
        let mut entries: Vec<_> = self
            .entries
            .iter()
            .filter(|entry| {
                query.bank.is_none_or(|bank| entry.address.bank == bank)
                    && query
                        .program
                        .is_none_or(|program| entry.address.program == program)
                    && query.name.as_ref().is_none_or(|query| {
                        entry
                            .search_name
                            .as_ref()
                            .is_some_and(|name| name.contains(query.as_str()))
                    })
            })
            .collect();
        if !preordered {
            entries.sort_unstable_by(|a, b| {
                use std::cmp::Ordering;
                let comparison = match sort {
                    ProgramSort::Name => match (&a.search_name, &b.search_name) {
                        (Some(a), Some(b)) => order.apply(a.cmp(b)),
                        (None, Some(_)) => Ordering::Greater,
                        (Some(_), None) => Ordering::Less,
                        (None, None) => Ordering::Equal,
                    },
                    ProgramSort::Bank => order.apply(a.address.bank.cmp(&b.address.bank)),
                    ProgramSort::Number => order.apply(a.address.program.cmp(&b.address.program)),
                };
                comparison.then_with(|| {
                    (a.address.bank, a.address.program).cmp(&(b.address.bank, b.address.program))
                })
            });
        }
        let mut pagination = None;
        if paginated {
            let page = query.page.unwrap_or(1);
            let page_size = query.page_size.unwrap_or(20);
            let total_items = entries.len();
            pagination = Some(CatalogPage {
                page,
                page_size,
                total_items,
                total_pages: total_items.div_ceil(page_size),
            });
            let offset = (page - 1).saturating_mul(page_size).min(total_items);
            let end = offset.saturating_add(page_size).min(total_items);
            return catalog_json(
                route,
                entries[offset..end]
                    .iter()
                    .map(|entry| &entry.json)
                    .collect(),
                pagination,
            );
        }
        catalog_json(
            route,
            entries.into_iter().map(|entry| &entry.json).collect(),
            pagination,
        )
    }
}

#[derive(serde::Serialize)]
struct CatalogPage {
    page: usize,
    page_size: usize,
    total_items: usize,
    total_pages: usize,
}

#[derive(serde::Serialize)]
struct CatalogResponse<'a> {
    group: u8,
    channel: u8,
    programs: Vec<&'a serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pagination: Option<CatalogPage>,
}

fn catalog_json(
    route: RouteAddress,
    programs: Vec<&serde_json::Value>,
    pagination: Option<CatalogPage>,
) -> String {
    serde_json::to_string(&CatalogResponse {
        group: route.group(),
        channel: route.channel() + 1,
        programs,
        pagination,
    })
    .expect("catalog contains JSON values")
}

pub struct RenameRequest {
    route: RouteAddress,
    program: ProgramAddress,
    name: String,
    reply: mpsc::SyncSender<RenameResult>,
}

pub enum RenameResult {
    Renamed,
    RouteMissing,
    ProgramMissing,
    Failed,
}

impl ProgramCatalog {
    pub fn channel() -> (Self, mpsc::Receiver<RenameRequest>) {
        let (names, requests) = mpsc::sync_channel(1);
        (
            Self {
                rows: Arc::new(Mutex::new(Vec::new())),
                names,
            },
            requests,
        )
    }

    pub fn get(&self, route: RouteAddress) -> Option<Arc<CatalogRoute>> {
        self.rows.lock().unwrap().get(route.index())?.clone()
    }

    pub fn name(&self, route: RouteAddress, program: ProgramAddress) -> Option<Arc<str>> {
        self.rows
            .lock()
            .unwrap()
            .get(route.index())?
            .as_ref()?
            .names
            .get(&(program.bank, program.program))
            .cloned()
    }

    pub fn rename(
        &self,
        route: RouteAddress,
        program: ProgramAddress,
        name: String,
        timeout: Duration,
    ) -> Option<RenameResult> {
        let (reply, result) = mpsc::sync_channel(1);
        self.names
            .try_send(RenameRequest {
                route,
                program,
                name,
                reply,
            })
            .ok()?;
        result.recv_timeout(timeout).ok()
    }

    fn refresh(&self, graph: &EffectGraph, rate: u32, routes: &[RouteAddress]) {
        let mut rows: Vec<_> = (0..RouteAddress::COUNT).map(|_| None).collect();
        for &route in routes {
            let mut names = BTreeMap::new();
            let entries: Vec<_> = graph
                .saved_programs(route, rate)
                .into_iter()
                .map(|status| {
                    let program = status.program_address().expect("catalog slot address");
                    let name = graph.program_name(route, program);
                    if let Some(name) = name {
                        names.insert((program.bank, program.program), Arc::from(name));
                    }
                    let mut entry = serde_json::json!(status);
                    entry["name"] = serde_json::json!(name);
                    CatalogProgram {
                        address: program,
                        search_name: name.map(str::to_lowercase),
                        json: entry,
                    }
                })
                .collect();
            let body = catalog_json(
                route,
                entries.iter().map(|entry| &entry.json).collect(),
                None,
            );
            rows[route.index()] = Some(Arc::new(CatalogRoute {
                body: Arc::from(body),
                names,
                entries,
            }));
        }
        *self.rows.lock().unwrap() = rows;
    }
}

pub struct GraphLoader {
    pub updates: Consumer<Generation>,
    pub retired: Producer<Generation>,
    pub saves: Producer<GraphSave>,
    pub saved_programs: Consumer<GraphSaveResult>,
    signal: SigId,
}

impl GraphLoader {
    pub fn start(
        path: &Path,
        rate: u32,
        routes: &[RouteAddress],
        catalog: Option<(ProgramCatalog, mpsc::Receiver<RenameRequest>)>,
    ) -> io::Result<(Self, Generation)> {
        let (updates, receive) = RingBuffer::new(1);
        let (retired, reclaim) = RingBuffer::new(1);
        let (saves, requests) = RingBuffer::new(routes.len().max(1));
        let (saved_programs, acknowledged) = RingBuffer::new(routes.len().max(1));
        let requested = Arc::new(AtomicBool::new(false));
        let signal = signal_hook::flag::register(libc::SIGUSR2, Arc::clone(&requested))?;
        let loader = Self {
            updates: receive,
            retired,
            saves,
            saved_programs: acknowledged,
            signal,
        };
        let path = path.to_owned();
        let routes = routes.to_vec();
        let (startup, initial) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("effect-graph-loader".into())
            .spawn(move || match prepare(&path, rate, &routes, 0) {
                Ok((initial, loaded, graph)) => {
                    if let Some((catalog, _)) = &catalog {
                        catalog.refresh(&graph, rate, &routes);
                    }
                    if startup.send(Ok(initial)).is_ok() {
                        drop(startup);
                        let mut worker = Worker {
                            path,
                            rate,
                            routes,
                            requested,
                            updates,
                            retired: reclaim,
                            saves: requests,
                            saved_programs,
                            catalog,
                        };
                        worker.run(loaded);
                    }
                }
                Err(error) => {
                    let _ = startup.send(Err(error));
                }
            })?;
        let graph = initial
            .recv()
            .map_err(|_| io::Error::other("effect graph loader stopped during startup"))??;
        eprintln!("Reload effect graph: kill -USR2 {}", std::process::id());
        eprintln!("Save effect defaults with CC112 or a program with CC113 (off, then on)");
        Ok((loader, graph))
    }
}

impl Drop for GraphLoader {
    fn drop(&mut self) {
        signal_hook::low_level::unregister(self.signal);
    }
}

fn prepare(
    path: &Path,
    rate: u32,
    routes: &[RouteAddress],
    revision: u64,
) -> io::Result<(Generation, Vec<u8>, EffectGraph)> {
    let bytes = EffectGraph::read(path)?;
    let graph = EffectGraph::decode(&bytes)?;
    graph.check_route_storage(rate, routes.len())?;
    let racks = routes
        .iter()
        .map(|&route| graph.prepare_route(rate, route).map(Some))
        .collect::<io::Result<_>>()?;
    Ok((Generation { revision, racks }, bytes, graph))
}

struct Worker {
    path: PathBuf,
    rate: u32,
    routes: Vec<RouteAddress>,
    requested: Arc<AtomicBool>,
    updates: Producer<Generation>,
    retired: Consumer<Generation>,
    saves: Consumer<GraphSave>,
    saved_programs: Producer<GraphSaveResult>,
    catalog: Option<(ProgramCatalog, mpsc::Receiver<RenameRequest>)>,
}

impl Worker {
    fn run(&mut self, mut loaded: Vec<u8>) {
        let mut revision = 0u64;
        let mut pending = false;
        while !self.updates.is_abandoned() || !self.saves.is_empty() {
            if let Ok(previous) = self.retired.pop() {
                drop(previous);
                pending = false;
                eprintln!("Reloaded effect graph from {}", self.path.display());
            }
            for _ in 0..self.routes.len() {
                if self.saved_programs.is_full() && !self.saved_programs.is_abandoned() {
                    break;
                }
                let Ok(save) = self.saves.pop() else { break };
                let result = if save.revision == revision {
                    match save.operation {
                        GraphMutation::Save { controls, program } => controls
                            .save(&self.path, save.address, program, &loaded)
                            .map(|bytes| Some((bytes, None))),
                        GraphMutation::Delete(program) => {
                            EffectGraph::delete_program(&self.path, save.address, program, &loaded)
                                .map(|result| result.map(|bytes| (bytes, None)))
                        }
                        GraphMutation::Transfer(transfer) => EffectGraph::transfer_program(
                            &self.path,
                            (save.address, transfer.source),
                            transfer.destination,
                            transfer.moving,
                            &loaded,
                        )
                        .map(|result| result.map(|(bytes, controls)| (bytes, Some(controls)))),
                    }
                } else {
                    Err(io::Error::other(
                        "graph changed since the save was requested",
                    ))
                };
                match result {
                    Ok(Some((bytes, transferred))) => {
                        loaded = bytes;
                        if let Some((catalog, _)) = &self.catalog {
                            match EffectGraph::decode(&loaded) {
                                Ok(graph) => catalog.refresh(&graph, self.rate, &self.routes),
                                Err(error) => {
                                    eprintln!("Could not refresh effect program catalog: {error}")
                                }
                            }
                        }
                        if !matches!(save.operation, GraphMutation::Save { program: None, .. }) {
                            let _ = self.saved_programs.push(GraphSaveResult {
                                save,
                                outcome: transferred.map_or(
                                    GraphWriteOutcome::Written,
                                    GraphWriteOutcome::Transferred,
                                ),
                            });
                        }
                        let action = match save.operation {
                            GraphMutation::Save { .. } => "Saved effect controls",
                            GraphMutation::Delete(_) => "Deleted effect program",
                            GraphMutation::Transfer(transfer) if transfer.moving => {
                                "Moved effect program"
                            }
                            GraphMutation::Transfer(_) => "Copied effect program",
                        };
                        eprintln!(
                            "{action} for {}:{} in {}",
                            save.address.group(),
                            save.address.channel() + 1,
                            self.path.display()
                        );
                    }
                    Ok(None) => {
                        let _ = self.saved_programs.push(GraphSaveResult {
                            save,
                            outcome: GraphWriteOutcome::Missing,
                        });
                    }
                    Err(error) => {
                        if save.command_id.is_some() {
                            let _ = self.saved_programs.push(GraphSaveResult {
                                save,
                                outcome: if error.kind() == io::ErrorKind::AlreadyExists {
                                    GraphWriteOutcome::Conflict
                                } else {
                                    GraphWriteOutcome::Failed
                                },
                            });
                        }
                        eprintln!(
                            "Could not update effect controls in {}: {error}",
                            self.path.display()
                        );
                    }
                }
            }
            if let Some((catalog, requests)) = &self.catalog {
                if let Ok(request) = requests.try_recv() {
                    let result = if !self.routes.contains(&request.route) {
                        RenameResult::RouteMissing
                    } else {
                        match EffectGraph::rename_program(
                            &self.path,
                            request.route,
                            request.program,
                            &request.name,
                            &loaded,
                        ) {
                            Ok(Some(bytes)) => {
                                loaded = bytes;
                                match EffectGraph::decode(&loaded) {
                                    Ok(graph) => {
                                        catalog.refresh(&graph, self.rate, &self.routes);
                                        RenameResult::Renamed
                                    }
                                    Err(error) => {
                                        eprintln!(
                                            "Could not refresh effect program names: {error}"
                                        );
                                        RenameResult::Failed
                                    }
                                }
                            }
                            Ok(None) => RenameResult::ProgramMissing,
                            Err(error) => {
                                eprintln!(
                                    "Could not rename effect program in {}: {error}",
                                    self.path.display()
                                );
                                RenameResult::Failed
                            }
                        }
                    };
                    let _ = request.reply.send(result);
                }
            }
            if !pending
                && !self.updates.is_abandoned()
                && self.requested.swap(false, Ordering::Relaxed)
            {
                match prepare(
                    &self.path,
                    self.rate,
                    &self.routes,
                    revision.wrapping_add(1),
                ) {
                    Ok((next, bytes, graph)) => {
                        let next_revision = next.revision;
                        if self.updates.push(next).is_ok() {
                            revision = next_revision;
                            loaded = bytes;
                            pending = true;
                            if let Some((catalog, _)) = &self.catalog {
                                catalog.refresh(&graph, self.rate, &self.routes);
                            }
                        }
                    }
                    Err(error) => eprintln!(
                        "Could not reload effect graph from {}: {error}; keeping current graph",
                        self.path.display()
                    ),
                }
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }
}
