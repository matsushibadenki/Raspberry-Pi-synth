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
        atomic::{AtomicBool, Ordering},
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
    saving: Arc<AtomicBool>,
}

impl Saver {
    pub fn request(&mut self) -> bool {
        if self.saving.load(Ordering::Acquire) || self.updates.is_full() {
            return false;
        }
        self.saving.store(true, Ordering::Release);
        if self.updates.push(Update::Save).is_err() {
            self.saving.store(false, Ordering::Release);
            return false;
        }
        true
    }
}

pub(super) fn start(path: PathBuf, bytes: Vec<u8>, manifest: Manifest) -> io::Result<Saver> {
    let (send, receive) = RingBuffer::new(1024);
    let saving = Arc::new(AtomicBool::new(false));
    let worker_saving = Arc::clone(&saving);
    thread::Builder::new()
        .name("groovebox-save".into())
        .spawn(move || work(&path, bytes, manifest, receive, &worker_saving))?;
    Ok(Saver {
        updates: send,
        saving,
    })
}

fn work(
    path: &Path,
    mut expected: Vec<u8>,
    mut manifest: Manifest,
    mut updates: Consumer<Update>,
    saving: &AtomicBool,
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
                    if data.len == 0 {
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
                    for (track, steps) in manifest.tracks.iter_mut().zip(&shadows) {
                        track
                            .recorded
                            .extend(steps.iter().map(|(&(pattern, step), data)| StoredStep {
                                pattern,
                                step,
                                notes: data.notes[..data.len].to_vec(),
                            }));
                    }
                    match replace_song(path, &expected, &manifest) {
                        Ok(bytes) => {
                            expected = bytes;
                            eprintln!("Saved groovebox MIDI loops: {}", path.display());
                        }
                        Err(error) => {
                            eprintln!(
                                "Could not save groovebox MIDI loops to {}: {error}",
                                path.display()
                            );
                        }
                    }
                    for track in &mut manifest.tracks {
                        track.recorded.clear();
                    }
                    saving.store(false, Ordering::Release);
                }
            }
        }
        if updates.is_abandoned() && updates.is_empty() {
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn replace_song(path: &Path, expected: &[u8], manifest: &Manifest) -> io::Result<Vec<u8>> {
    let mut bytes = serde_json::to_vec(manifest)?;
    bytes.push(b'\n');
    if bytes.len() as u64 > MAX_MANIFEST_BYTES {
        return Err(io::Error::other(
            "saved song would exceed the song size limit",
        ));
    }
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
        return Err(io::Error::other(
            "song was edited on disk since load or the last save; restart with the edited file before saving",
        ));
    }
    temp.persist(path)?;
    Ok(bytes)
}
