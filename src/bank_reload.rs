//! Off-thread loading and retirement for the bank used by Program Change.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use raspberry_pi_synth::preset::{Patch, ProgramAddress, ProgramBanks};
use rtrb::{Consumer, Producer, RingBuffer};
use signal_hook::SigId;

pub struct LiveProgramBanks {
    active: ProgramBanks,
    updates: Consumer<ProgramBanks>,
    retired: Producer<ProgramBanks>,
    signal: SigId,
}

impl LiveProgramBanks {
    pub fn start(path: &Path) -> io::Result<Self> {
        let (updates, receive) = RingBuffer::new(1);
        let (retired, reclaim) = RingBuffer::new(1);
        let reload = Arc::new(AtomicBool::new(false));
        let requested = Arc::clone(&reload);
        let (startup, initial) = mpsc::sync_channel(1);
        let directory = path.to_owned();
        std::thread::Builder::new()
            .name("program-bank-loader".into())
            .spawn(move || {
                let result = ProgramBanks::load(&directory);
                let loaded = result.is_ok();
                if startup.send(result).is_ok() && loaded {
                    drop(startup);
                    reload_worker(directory, requested, updates, reclaim);
                }
            })?;
        let active = initial
            .recv()
            .map_err(|_| io::Error::other("program bank loader stopped during startup"))??;
        let signal = signal_hook::flag::register(libc::SIGHUP, reload)?;
        eprintln!("Reload program banks: kill -HUP {}", std::process::id());
        Ok(Self {
            active,
            updates: receive,
            retired,
            signal,
        })
    }

    /// Swaps ownership without loading or freeing any banks on the audio thread.
    pub fn refresh(&mut self) {
        if self.updates.is_empty() || self.retired.is_full() {
            return;
        }
        if let Ok(next) = self.updates.pop() {
            let previous = std::mem::replace(&mut self.active, next);
            // This is the sole producer. The free retirement slot cannot fill
            // between the check and this push.
            let _ = self.retired.push(previous);
        }
    }

    pub fn get(&mut self, address: ProgramAddress) -> Option<Patch> {
        self.refresh();
        self.active.get(address)
    }
}

impl Drop for LiveProgramBanks {
    fn drop(&mut self) {
        signal_hook::low_level::unregister(self.signal);
    }
}

fn reload_worker(
    directory: PathBuf,
    requested: Arc<AtomicBool>,
    mut updates: Producer<ProgramBanks>,
    mut retired: Consumer<ProgramBanks>,
) {
    let mut awaiting_install = false;
    while !updates.is_abandoned() {
        if let Ok(previous) = retired.pop() {
            drop(previous);
            awaiting_install = false;
            eprintln!("Reloaded program banks from {}", directory.display());
        }

        // Wait for the acknowledgement before preparing another replacement.
        // This keeps the retirement slot free whenever an update is published.
        if !awaiting_install && requested.swap(false, Ordering::Relaxed) {
            match ProgramBanks::load(&directory) {
                Ok(banks) => awaiting_install = updates.push(banks).is_ok(),
                Err(error) => eprintln!(
                    "Could not reload program banks from {}: {error}; keeping the current bank data",
                    directory.display()
                ),
            }
        }

        std::thread::sleep(Duration::from_millis(25));
    }
}
