//! Mirrors recorded steps and mix settings and saves the song on a worker.

use super::{MAX_MANIFEST_BYTES, Manifest, RecordedStep, StoredStep, TrackMix};
use rtrb::{Consumer, Producer, RingBuffer};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    },
    thread,
    time::Duration,
};

pub(super) enum Update {
    Step {
        track: usize,
        pattern: usize,
        step: usize,
        data: RecordedStep,
    },
    Mix {
        track: usize,
        mix: TrackMix,
    },
    Scene {
        slot: usize,
        mixes: super::mix::Scene,
    },
    SectionScene {
        index: usize,
        scene: Option<u8>,
    },
    Save,
    TransferResult {
        moving: bool,
        result: Result<(), TransferError>,
    },
    HistoryResult {
        redo: bool,
        result: HistoryResult,
    },
}

#[derive(Clone, Copy)]
pub(super) enum TransferError {
    SelectSourceAndDestination,
    SamePattern,
    SourceEmpty,
    DestinationOccupied,
    DestinationTooShort,
}

impl TransferError {
    fn message(self) -> &'static str {
        match self {
            Self::SelectSourceAndDestination => "select a valid source and destination",
            Self::SamePattern => "source and destination are identical",
            Self::SourceEmpty => "source recording is empty",
            Self::DestinationOccupied => "destination already contains a recording",
            Self::DestinationTooShort => "recorded steps do not fit the destination",
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum HistoryResult {
    Applied,
    Empty,
    Changed,
}

impl HistoryResult {
    fn message(self) -> &'static str {
        match self {
            Self::Applied => "applied",
            Self::Empty => "no edit available",
            Self::Changed => "skipped edit because the recording has changed",
        }
    }
}

pub(super) struct Saver {
    pub updates: Producer<Update>,
    phase: Arc<AtomicU8>,
    revision: u64,
    submitted_revision: u64,
    last_saved_revision: u64,
}

const IDLE: u8 = 0;
const QUEUED: u8 = 1;
const WRITING: u8 = 2;
const SAVED: u8 = 3;
const FILE_CONFLICT: u8 = 4;
const WRITE_FAILED: u8 = 5;

impl Saver {
    pub fn send_change(&mut self, update: Update) -> bool {
        if self.updates.push(update).is_err() {
            return false;
        }
        self.revision = self.revision.wrapping_add(1);
        true
    }

    pub fn request(&mut self) -> bool {
        let previous = self.phase.load(Ordering::Acquire);
        if matches!(previous, QUEUED | WRITING) || self.updates.is_full() {
            return false;
        }
        self.phase.store(QUEUED, Ordering::Release);
        if self.updates.push(Update::Save).is_err() {
            self.phase.store(previous, Ordering::Release);
            return false;
        }
        // Only one save can be in flight. The FIFO marker identifies exactly
        // which edits this write covers, even if later edits reach the worker.
        if previous == SAVED {
            self.last_saved_revision = self.submitted_revision;
        }
        self.submitted_revision = self.revision;
        true
    }

    pub fn status(&self, requested: bool, pending_edits: bool) -> crate::monitor::SongSaveStatus {
        let phase = self.phase.load(Ordering::Acquire);
        let saved_revision = if phase == SAVED {
            self.submitted_revision
        } else {
            self.last_saved_revision
        };
        let (state, error) = match phase {
            WRITING => ("writing", None),
            _ if requested => ("queued", None),
            QUEUED => ("queued", None),
            SAVED => ("saved", None),
            FILE_CONFLICT => ("failed", Some("file_conflict")),
            WRITE_FAILED => ("failed", Some("write_error")),
            _ => ("idle", None),
        };
        crate::monitor::SongSaveStatus {
            state,
            error,
            unsaved_changes: pending_edits || self.revision != saved_revision,
        }
    }
}

pub(super) fn start(path: PathBuf, bytes: Vec<u8>, manifest: Manifest) -> io::Result<Saver> {
    let (send, receive) = RingBuffer::new(1024);
    let phase = Arc::new(AtomicU8::new(IDLE));
    let worker_phase = Arc::clone(&phase);
    thread::Builder::new()
        .name("groovebox-save".into())
        .spawn(move || work(&path, bytes, manifest, receive, &worker_phase))?;
    Ok(Saver {
        updates: send,
        phase,
        revision: 0,
        submitted_revision: 0,
        last_saved_revision: 0,
    })
}

fn work(
    path: &Path,
    mut expected: Vec<u8>,
    mut manifest: Manifest,
    mut updates: Consumer<Update>,
    phase: &AtomicU8,
) {
    let mut shadows: Vec<BTreeMap<(usize, usize), RecordedStep>> = manifest
        .tracks
        .iter_mut()
        .map(|track| {
            track
                .recorded
                .drain(..)
                .map(|stored| {
                    let mut data = RecordedStep::default();
                    data.pedal = stored.pedal;
                    for note in stored.notes {
                        data.insert(note);
                    }
                    ((stored.pattern, stored.step), data)
                })
                .collect()
        })
        .collect();

    loop {
        while let Ok(update) = updates.pop() {
            match update {
                Update::Step {
                    track,
                    pattern,
                    step,
                    data,
                } => {
                    if data.is_empty() {
                        shadows[track].remove(&(pattern, step));
                    } else {
                        shadows[track].insert((pattern, step), data);
                    }
                }
                Update::Mix { track, mix } => {
                    manifest.tracks[track].mix = mix;
                }
                Update::Scene { slot, mixes } => {
                    if slot >= manifest.mix_scenes.len() {
                        manifest.mix_scenes.resize_with(slot + 1, || None);
                    }
                    manifest.mix_scenes[slot] = Some(mixes[..manifest.tracks.len()].to_vec());
                }
                Update::SectionScene { index, scene } => {
                    let song = manifest.song.as_mut().expect("validated section edit");
                    song.sections[index].mix_scene = scene;
                }
                Update::TransferResult { moving, result } => {
                    let (operation, completed) = if moving {
                        ("move", "moved")
                    } else {
                        ("copy", "copied")
                    };
                    let message = result.err().map_or(completed, TransferError::message);
                    eprintln!("Groovebox MIDI loop {operation}: {message}");
                }
                Update::HistoryResult { redo, result } => {
                    let operation = if redo { "redo" } else { "undo" };
                    eprintln!("Groovebox MIDI loop {operation}: {}", result.message());
                }
                Update::Save => {
                    phase.store(WRITING, Ordering::Release);
                    for (track, steps) in manifest.tracks.iter_mut().zip(&shadows) {
                        track
                            .recorded
                            .extend(steps.iter().map(|(&(pattern, step), data)| StoredStep {
                                pattern,
                                step,
                                notes: data.notes[..data.len].to_vec(),
                                pedal: data.pedal,
                            }));
                    }
                    let result = match replace_song(path, &expected, &manifest) {
                        Ok(WriteOutcome::Written(bytes)) => {
                            expected = bytes;
                            eprintln!("Saved groovebox MIDI loops: {}", path.display());
                            SAVED
                        }
                        Ok(WriteOutcome::FileConflict) => {
                            eprintln!(
                                "Could not save groovebox MIDI loops to {}: song changed on disk since load or last save",
                                path.display()
                            );
                            FILE_CONFLICT
                        }
                        Err(error) => {
                            eprintln!(
                                "Could not save groovebox MIDI loops to {}: {error}",
                                path.display()
                            );
                            WRITE_FAILED
                        }
                    };
                    for track in &mut manifest.tracks {
                        track.recorded.clear();
                    }
                    phase.store(result, Ordering::Release);
                }
            }
        }
        if updates.is_abandoned() && updates.is_empty() {
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }
}

enum WriteOutcome {
    Written(Vec<u8>),
    FileConflict,
}

fn replace_song(path: &Path, expected: &[u8], manifest: &Manifest) -> io::Result<WriteOutcome> {
    // Expression curves can make a dense song much larger than its original JSON.
    // Bound the worker's buffer while serializing, before replacing the old file.
    struct SongBytes(Vec<u8>);

    impl Write for SongBytes {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            if data.len() > MAX_MANIFEST_BYTES as usize - self.0.len() {
                return Err(io::Error::other(
                    "saved song would exceed the song size limit",
                ));
            }
            self.0.extend_from_slice(data);
            Ok(data.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    let mut output = SongBytes(Vec::new());
    serde_json::to_writer(&mut output, manifest)?;
    output.write_all(b"\n")?;
    let bytes = output.0;
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("song has no parent directory"))?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    temp.write_all(&bytes)?;

    temp.as_file()
        .set_permissions(path.metadata()?.permissions())?;
    temp.as_file().sync_all()?;
    let mut actual = Vec::new();
    File::open(path)?
        .take(expected.len() as u64 + 1)
        .read_to_end(&mut actual)?;
    if actual != expected {
        return Ok(WriteOutcome::FileConflict);
    }
    temp.persist(path)?;
    Ok(WriteOutcome::Written(bytes))
}
