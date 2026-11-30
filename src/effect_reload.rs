//! Prepare, save, and retire effect graphs off the playback thread.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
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
pub struct GraphSave {
    pub revision: u64,
    pub address: RouteAddress,
    pub controls: GraphControls,
    pub program: Option<ProgramAddress>,
}

pub struct GraphLoader {
    pub updates: Consumer<Generation>,
    pub retired: Producer<Generation>,
    pub saves: Producer<GraphSave>,
    pub saved_programs: Consumer<GraphSave>,
    signal: SigId,
}

impl GraphLoader {
    pub fn start(
        path: &Path,
        rate: u32,
        routes: &[RouteAddress],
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
                Ok((initial, loaded)) => {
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
) -> io::Result<(Generation, Vec<u8>)> {
    let bytes = EffectGraph::read(path)?;
    let graph = EffectGraph::decode(&bytes)?;
    graph.check_route_storage(rate, routes.len())?;
    let racks = routes
        .iter()
        .map(|&route| graph.prepare_route(rate, route).map(Some))
        .collect::<io::Result<_>>()?;
    Ok((Generation { revision, racks }, bytes))
}

struct Worker {
    path: PathBuf,
    rate: u32,
    routes: Vec<RouteAddress>,
    requested: Arc<AtomicBool>,
    updates: Producer<Generation>,
    retired: Consumer<Generation>,
    saves: Consumer<GraphSave>,
    saved_programs: Producer<GraphSave>,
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
                    save.controls
                        .save(&self.path, save.address, save.program, &loaded)
                } else {
                    Err(io::Error::other(
                        "graph changed since the save was requested",
                    ))
                };
                match result {
                    Ok(bytes) => {
                        loaded = bytes;
                        if let Some(program) = save.program {
                            let _ = self.saved_programs.push(save);
                            eprintln!("Saved effect program {}:{}", program.bank, program.program);
                        }
                        eprintln!(
                            "Saved effect controls for {}:{} to {}",
                            save.address.group(),
                            save.address.channel() + 1,
                            self.path.display()
                        );
                    }
                    Err(error) => eprintln!(
                        "Could not save effect controls to {}: {error}",
                        self.path.display()
                    ),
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
                    Ok((next, bytes)) => {
                        let next_revision = next.revision;
                        if self.updates.push(next).is_ok() {
                            revision = next_revision;
                            loaded = bytes;
                            pending = true;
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
