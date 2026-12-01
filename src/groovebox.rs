//! Startup preparation and frame-aligned scheduling of dedicated sequencer routes.

use super::{Route, SoundOptions, StereoFrame, StereoFrame64};
use raspberry_pi_synth::{
    audio::MixGate,
    instruments::InstrumentKind,
    midi::{ControlValue, MemberEvent, Message, Transport},
    preset::{self, Patch},
    rhythm::{ClockSource, PlaybackStatus, Sequence, Sequencer, Song},
    sampler::BankCache,
    ump::RouteAddress,
};
use serde::{Deserialize, Serialize};

#[path = "groovebox/history.rs"]
mod history;
use history::{Edit, History, Location};

#[path = "groovebox/mix.rs"]
mod mix;
use crate::monitor::{MixSceneStatus, TrackMixStatus};
use mix::{MAX_TRACKS, Scenes, TrackMix};

#[path = "groovebox/save.rs"]
mod save;
use std::{
    collections::VecDeque,
    error::Error,
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    bpm: f64,
    #[serde(default)]
    swing: f64,
    steps_per_beat: u8,
    #[serde(default)]
    clock: ClockSource,
    pattern_steps: Vec<usize>,
    song: Option<Song>,
    tracks: Vec<TrackSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    mix_scenes: Vec<Option<Vec<TrackMix>>>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct TrackSpec {
    channel: u8,
    instrument: String,
    sample_bank: Option<PathBuf>,
    preset: Option<PathBuf>,
    #[serde(default)]
    one_shot: bool,
    patterns: Vec<Vec<Vec<Note>>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    recorded: Vec<StoredStep>,
    #[serde(default, skip_serializing_if = "TrackMix::is_default")]
    mix: TrackMix,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct StoredStep {
    pattern: usize,
    step: usize,
    notes: Vec<RecordedNote>,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Note {
    note: u8,
    velocity: u8,
    #[serde(default = "one_step")]
    gate_steps: u8,
}

fn one_step() -> u8 {
    1
}

const STEP_NOTES: usize = 8;
// Compact JSON for a fully populated recording fits within this limit.
const MAX_MANIFEST_BYTES: u64 = 64 * 1024 * 1024;
const MOVE_CC: u8 = 9;
const UNDO_CC: u8 = 12;
const REDO_CC: u8 = 13;
const TRACK_GAIN_CC: u8 = 52;
const TRACK_PAN_CC: u8 = 53;
const SCENE_SLOT_CC: u8 = 54;
const SCENE_STORE_CC: u8 = 55;
const SCENE_RECALL_CC: u8 = 56;
const SCENE_QUEUE_CC: u8 = 57;
const EDIT_SECTION_CC: u8 = 58;
const SECTION_SCENE_CC: u8 = 59;
const SECTION_JUMP_CC: u8 = 60;
const CANCEL_SECTION_JUMP_CC: u8 = 61;
const SAVE_CC: u8 = 89;
const EDIT_PATTERN_CC: u8 = 90;
const ERASE_CC: u8 = 92;
const TRACK_MUTE_CC: u8 = 94;
const TRACK_SOLO_CC: u8 = 95;
const COPY_TRACK_CC: u8 = 117;
const COPY_PATTERN_CC: u8 = 118;
const COPY_CC: u8 = 119;
const UPDATES_PER_BLOCK: usize = 16;

#[derive(Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct RecordedNote {
    note: u8,
    velocity: u16,
    gate_steps: u8,
}

#[derive(Clone, Copy, Default)]
struct RecordedStep {
    notes: [RecordedNote; STEP_NOTES],
    len: usize,
    keys: u128,
    dirty: bool,
}

impl RecordedStep {
    fn insert(&mut self, hit: RecordedNote) -> bool {
        if let Some(old) = self.notes[..self.len]
            .iter_mut()
            .find(|old| old.note == hit.note)
        {
            *old = hit;
            true
        } else if self.len < STEP_NOTES {
            self.notes[self.len] = hit;
            self.len += 1;
            self.keys |= 1 << hit.note;
            true
        } else {
            false
        }
    }

    fn set_gate(&mut self, note: u8, gate_steps: u8) -> bool {
        if let Some(hit) = self.notes[..self.len]
            .iter_mut()
            .find(|hit| hit.note == note)
            && hit.gate_steps != gate_steps
        {
            hit.gate_steps = gate_steps;
            return true;
        }
        false
    }
}

#[derive(Clone, Copy)]
enum Capture {
    Waiting {
        velocity: u16,
        released: bool,
        revision: u64,
    },
    Held {
        pattern: usize,
        step: usize,
        elapsed: u8,
    },
}

struct Recorder {
    selected: usize,
    armed: bool,
    notes: [Option<Capture>; 128],
    source_channels: [u8; 128],
}

impl Recorder {
    fn new() -> Self {
        Self {
            selected: 0,
            armed: false,
            notes: [None; 128],
            source_channels: [0; 128],
        }
    }

    fn checkpoint(&self, tracks: &mut [Track]) {
        for (note, capture) in self.notes.iter().enumerate() {
            if let Some(Capture::Held {
                pattern,
                step,
                elapsed,
            }) = *capture
            {
                tracks[self.selected].edit_recorded(pattern, step, |recorded| {
                    recorded.set_gate(note as u8, elapsed + 1)
                });
            }
        }
    }

    fn finish(&mut self, tracks: &mut [Track]) {
        for (note, capture) in self.notes.iter_mut().enumerate() {
            if let Some(Capture::Held {
                pattern,
                step,
                elapsed,
            }) = capture.take()
            {
                tracks[self.selected].edit_recorded(pattern, step, |recorded| {
                    recorded.set_gate(note as u8, elapsed + 1)
                });
            }
        }
    }

    fn input(&mut self, track: &mut Track, note: u8, velocity: u16) {
        let Some(capture) = self.notes.get_mut(usize::from(note)) else {
            return;
        };
        if velocity == 0 {
            match capture {
                Some(Capture::Waiting { released, .. }) => *released = true,
                Some(Capture::Held {
                    pattern,
                    step,
                    elapsed,
                }) => {
                    let gate_steps = *elapsed + 1;
                    track.edit_recorded(*pattern, *step, |recorded| {
                        recorded.set_gate(note, gate_steps)
                    });
                    *capture = None;
                }
                None => {}
            }
        } else {
            if let Some(Capture::Held {
                pattern,
                step,
                elapsed,
            }) = *capture
            {
                track.edit_recorded(pattern, step, |recorded| {
                    recorded.set_gate(note, elapsed + 1)
                });
            }
            *capture = Some(Capture::Waiting {
                velocity,
                released: false,
                revision: track.recording_revision,
            });
        }
    }

    fn forget_pattern(&mut self, pattern: usize) {
        for capture in &mut self.notes {
            if matches!(capture, Some(Capture::Held { pattern: source, .. }) if *source == pattern)
            {
                *capture = None;
            }
        }
    }

    fn step(&mut self, track: &mut Track, pattern: usize, step: usize) {
        for (note, capture) in self.notes.iter_mut().enumerate() {
            match *capture {
                Some(Capture::Waiting {
                    velocity,
                    released,
                    revision,
                }) => {
                    // A press waiting for the next step must not restore an
                    // erased pattern. Presses landing in other patterns survive.
                    if revision < track.erased_at[pattern] {
                        *capture = None;
                        continue;
                    }
                    let accepted = track.edit_recorded(pattern, step, |recorded| {
                        recorded.insert(RecordedNote {
                            note: note as u8,
                            velocity,
                            gate_steps: 1,
                        })
                    });
                    *capture = if accepted && !released && !track.one_shot {
                        Some(Capture::Held {
                            pattern,
                            step,
                            elapsed: 0,
                        })
                    } else {
                        None
                    };
                }
                Some(Capture::Held {
                    pattern,
                    step,
                    elapsed,
                }) => {
                    if elapsed == 126 {
                        track.edit_recorded(pattern, step, |recorded| {
                            recorded.set_gate(note as u8, 128)
                        });
                        *capture = None;
                    } else {
                        *capture = Some(Capture::Held {
                            pattern,
                            step,
                            elapsed: elapsed + 1,
                        });
                    }
                }
                None => {}
            }
        }
    }
}

fn velocity_16(value: u8) -> u16 {
    ((u32::from(value) * u32::from(u16::MAX) + 63) / 127) as u16
}

#[derive(Clone, Copy, Default)]
struct Gate {
    remaining: u8,
    recorded_pattern: Option<u8>,
}

struct Track {
    patterns: Vec<Vec<Vec<Note>>>,
    recorded: Vec<Vec<RecordedStep>>,
    pending: VecDeque<(usize, usize)>,
    gates: [Gate; 128],
    recording_revision: u64,
    erased_at: Vec<u64>,
    held: usize,
    one_shot: bool,
    mix: TrackMix,
}

impl Track {
    fn edit_recorded(
        &mut self,
        pattern: usize,
        step: usize,
        edit: impl FnOnce(&mut RecordedStep) -> bool,
    ) -> bool {
        let data = &mut self.recorded[pattern][step];
        if !edit(data) {
            return false;
        }
        if !data.dirty {
            data.dirty = true;
            // The queue has one slot per step. A dirty step is queued at most once.
            self.pending.push_back((pattern, step));
        }
        true
    }

    fn record_step(&mut self, pattern: usize, step: usize, source: RecordedStep) {
        if source.len != 0 {
            self.edit_recorded(pattern, step, |data| {
                // A previous erase may already have queued this step.
                *data = RecordedStep {
                    dirty: data.dirty,
                    ..source
                };
                true
            });
        }
    }

    fn recording_matches(&self, pattern: usize, expected: &[RecordedStep]) -> bool {
        let recording = &self.recorded[pattern];
        expected.len() <= recording.len()
            && recording.iter().zip(expected).all(|(actual, expected)| {
                actual.notes[..actual.len] == expected.notes[..expected.len]
            })
            && recording[expected.len()..].iter().all(|step| step.len == 0)
    }

    fn erase_pattern(&mut self, pattern: usize) {
        self.recording_revision += 1;
        self.erased_at[pattern] = self.recording_revision;
        for step in 0..self.recorded[pattern].len() {
            self.edit_recorded(pattern, step, |data| {
                if data.len == 0 {
                    return false;
                }
                data.len = 0;
                data.keys = 0;
                true
            });
        }
    }

    fn release_recorded_pattern(
        &mut self,
        route: &mut Route,
        pattern: usize,
        before_note_off: impl FnOnce(&mut Route),
    ) {
        if self.held == 0 {
            return;
        }
        let mut before_note_off = Some(before_note_off);
        for (note, gate) in self.gates.iter_mut().enumerate() {
            if gate.recorded_pattern == Some(pattern as u8) {
                if let Some(render) = before_note_off.take() {
                    render(route);
                }
                *gate = Gate::default();
                route.apply_instrument_midi(Message::NoteOff(note as u8));
                self.held -= 1;
            }
        }
    }

    fn step(
        &mut self,
        route: &mut Route,
        position: Option<(usize, usize)>,
        frame: usize,
        mono: &mut [f32],
        scratch: &mut [StereoFrame],
        mix: &mut [StereoFrame64],
    ) {
        let notes: &[Note] = position.map_or(&[], |(pattern, step)| &self.patterns[pattern][step]);
        let recorded = position.map_or_else(RecordedStep::default, |(pattern, step)| {
            self.recorded[pattern][step]
        });
        if self.held == 0 && notes.is_empty() && recorded.len == 0 {
            return;
        }

        let mut due = [0; 128];
        let mut count = 0;
        if self.held != 0 {
            for (key, gate) in self
                .gates
                .iter_mut()
                .enumerate()
                .filter(|(_, gate)| gate.remaining != 0)
            {
                gate.remaining = if position.is_some() {
                    gate.remaining - 1
                } else {
                    0
                };
                if gate.remaining == 0 {
                    gate.recorded_pattern = None;
                    due[count] = key as u8;
                    count += 1;
                }
            }
        }
        if count == 0 && notes.is_empty() && recorded.len == 0 {
            return;
        }
        route.render_to(frame, mono, scratch, mix);
        for &note in &due[..count] {
            route.apply_instrument_midi(Message::NoteOff(note));
            self.held -= 1;
        }

        let mut hits = recorded.notes;
        let mut len = recorded.len;
        for hit in notes
            .iter()
            .filter(|hit| recorded.keys & (1 << hit.note) == 0)
            .take(STEP_NOTES - len)
        {
            hits[len] = RecordedNote {
                note: hit.note,
                velocity: velocity_16(hit.velocity),
                gate_steps: hit.gate_steps,
            };
            len += 1;
        }
        let pattern = position.map(|(pattern, _)| pattern as u8);
        for (index, &hit) in hits[..len].iter().enumerate() {
            let recorded_pattern = if index < recorded.len { pattern } else { None };
            self.trigger(route, hit, recorded_pattern);
        }
    }

    fn trigger(&mut self, route: &mut Route, hit: RecordedNote, recorded_pattern: Option<u8>) {
        if self.one_shot {
            if let Some(instrument) = &mut route.instrument {
                instrument.trigger_sample(hit.note, f64::from(hit.velocity) / 65_535.0);
            }
            return;
        }
        let gate = &mut self.gates[usize::from(hit.note)];
        if gate.remaining != 0 {
            route.apply_instrument_midi(Message::NoteOff(hit.note));
        } else {
            self.held += 1;
        }
        *gate = Gate {
            remaining: hit.gate_steps,
            recorded_pattern,
        };
        route.apply_instrument_midi(Message::Midi2NoteOn {
            note: hit.note,
            velocity: hit.velocity,
        });
    }

    fn clear(&mut self, route: &mut Route) {
        if self.held != 0 {
            for (note, gate) in self.gates.iter_mut().enumerate() {
                if std::mem::take(gate).remaining != 0 {
                    route.apply_instrument_midi(Message::NoteOff(note as u8));
                }
            }
            self.held = 0;
        }
    }
}

pub(super) struct Groovebox {
    clock: Sequencer,
    group: u8,
    tracks: Vec<Track>,
    recorder: Recorder,
    saver: save::Saver,
    save_requested: bool,
    save_held: bool,
    mix_dirty: u8,
    assignments_dirty: u128,
    edit_section: Option<usize>,
    scenes: Scenes,
    edit_track: Option<usize>,
    edit_pattern: Option<usize>,
    erase_held: bool,
    copy_track: Option<usize>,
    copy_pattern: Option<usize>,
    copy_held: bool,
    move_held: bool,
    transfer_result: Option<(bool, Result<(), save::TransferError>)>,
    history: History,
    undo_held: bool,
    redo_held: bool,
    history_result: Option<(bool, save::HistoryResult)>,
    cursor: usize,
}

impl Groovebox {
    pub fn load(
        path: &Path,
        rate: u32,
        group: u8,
        fallback: Patch,
        banks: &mut BankCache,
    ) -> Result<(Self, Vec<Route>), Box<dyn Error>> {
        let save_path = path.canonicalize()?;
        let mut bytes = Vec::new();
        File::open(&save_path)?
            .take(MAX_MANIFEST_BYTES + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_MANIFEST_BYTES {
            return Err("groovebox manifest exceeds 64 MiB".into());
        }
        let manifest: Manifest = serde_json::from_slice(&bytes)?;
        if !(1..=MAX_TRACKS).contains(&manifest.tracks.len())
            || !(1..=128).contains(&manifest.pattern_steps.len())
            || manifest
                .pattern_steps
                .iter()
                .any(|steps| !(1..=128).contains(steps))
        {
            return Err("groovebox requires 1–8 tracks and 1–128 patterns of 1–128 steps".into());
        }

        let scenes = Scenes::load(&manifest.mix_scenes, manifest.tracks.len())?;

        // A single clock supplies pattern/step positions for every track.
        let timeline = manifest
            .pattern_steps
            .iter()
            .map(|&steps| vec![Vec::new(); steps])
            .collect();
        let mut sequence = Sequence::new(
            manifest.bpm,
            manifest.swing,
            manifest.steps_per_beat,
            timeline,
        )?
        .with_clock(manifest.clock)?;
        if let Some(song) = manifest.song.clone() {
            for (index, section) in song.sections.iter().enumerate() {
                if let Some(slot) = section.mix_scene
                    && !scenes.contains(usize::from(slot))
                {
                    return Err(
                        format!("song section {index} refers to missing mix scene {slot}").into(),
                    );
                }
            }
            sequence = sequence.with_song(song)?;
        }
        let clock =
            Sequencer::new(Arc::new(sequence), rate).ok_or("invalid groovebox sample rate")?;
        let base = path.parent().unwrap_or(Path::new("."));
        let mut tracks = Vec::new();
        let mut routes = Vec::new();

        let total_steps = manifest.pattern_steps.iter().sum();
        for spec in &manifest.tracks {
            let address = spec
                .channel
                .checked_sub(1)
                .and_then(|channel| RouteAddress::new(group, channel))
                .ok_or("groovebox track channel must be 1–16")?;
            let instrument = InstrumentKind::parse(&spec.instrument)
                .ok_or("unknown groovebox track instrument")?;
            if spec.one_shot && instrument != InstrumentKind::Sampler {
                return Err("groovebox one_shot requires the sampler instrument".into());
            }
            if spec.sample_bank.is_some() != (instrument == InstrumentKind::Sampler) {
                return Err("groovebox sampler tracks require sample_bank".into());
            }
            if spec.patterns.len() != manifest.pattern_steps.len()
                || !spec
                    .patterns
                    .iter()
                    .zip(&manifest.pattern_steps)
                    .all(|(pattern, &length)| {
                        pattern.len() == length
                            && pattern.iter().all(|step| {
                                let mut notes = 0u128;
                                step.len() <= 8
                                    && step.iter().all(|hit| {
                                        if hit.note > 127
                                            || !(1..=127).contains(&hit.velocity)
                                            || !(1..=128).contains(&hit.gate_steps)
                                        {
                                            return false;
                                        }
                                        let bit = 1 << hit.note;
                                        let unique = notes & bit == 0;
                                        notes |= bit;
                                        unique
                                    })
                            })
                    })
            {
                return Err("invalid groovebox track patterns, step lengths or hits".into());
            }
            let patch = if let Some(preset_path) = &spec.preset {
                preset::decode_patch(&preset::read(&base.join(preset_path))?)?
            } else {
                fallback
            };
            let bank = spec
                .sample_bank
                .as_ref()
                .map(|path| banks.load(base.join(path)))
                .transpose()?;
            routes.push(Route::new(
                address,
                rate,
                patch,
                SoundOptions {
                    instrument,
                    sampler_bank: bank.as_ref(),
                    ..SoundOptions::default()
                },
            )?);
            let mut recorded: Vec<Vec<RecordedStep>> = manifest
                .pattern_steps
                .iter()
                .map(|&length| vec![RecordedStep::default(); length])
                .collect();
            for saved in &spec.recorded {
                let Some(data) = recorded
                    .get_mut(saved.pattern)
                    .and_then(|pattern| pattern.get_mut(saved.step))
                else {
                    return Err("recorded MIDI step outside its pattern".into());
                };
                if data.len != 0 || !(1..=STEP_NOTES).contains(&saved.notes.len()) {
                    return Err("duplicate recorded step or invalid recorded step size".into());
                }
                for &note in &saved.notes {
                    if note.note > 127
                        || note.velocity == 0
                        || !(1..=128).contains(&note.gate_steps)
                        || data.keys & (1 << note.note) != 0
                    {
                        return Err("invalid or duplicate recorded MIDI note".into());
                    }
                    data.insert(note);
                }
            }
            tracks.push(Track {
                recorded,
                pending: VecDeque::with_capacity(total_steps),
                patterns: spec.patterns.clone(),
                gates: [Gate::default(); 128],
                recording_revision: 0,
                erased_at: vec![0; manifest.pattern_steps.len()],
                held: 0,
                one_shot: spec.one_shot,
                mix: spec.mix,
            });
        }
        let any_solo = tracks.iter().any(|track| track.mix.solo);
        for (track, route) in tracks.iter().zip(&mut routes) {
            route.mix_gate = MixGate::with_settings(
                rate,
                track.mix.settings(),
                track.mix.effective_muted(any_solo),
            )
            .ok_or("track pan must be between -1 and 1 and gain_db between -60 and 12")?;
        }
        let saver = save::start(save_path, bytes, manifest)?;
        Ok((
            Self {
                clock,
                group,
                tracks,
                recorder: Recorder::new(),
                saver,
                save_requested: false,
                save_held: false,
                mix_dirty: 0,
                assignments_dirty: 0,
                edit_section: None,
                scenes,
                edit_track: None,
                edit_pattern: None,
                erase_held: false,
                copy_track: None,
                copy_pattern: None,
                copy_held: false,
                move_held: false,
                transfer_result: None,
                history: History::new(),
                undo_held: false,
                redo_held: false,
                history_result: None,
                cursor: 0,
            },
            routes,
        ))
    }

    pub fn group(&self) -> u8 {
        self.group
    }

    pub fn clock_mask(&self) -> u16 {
        if self.clock.uses_midi_clock() {
            1 << self.group
        } else {
            0
        }
    }

    pub fn begin_block(&mut self) {
        self.cursor = 0;
    }

    pub fn control(message: Message) -> Option<(u8, ControlValue)> {
        let (number, value) = match message {
            Message::ControlChange { number, value } if value <= 127 => {
                (number, ControlValue::Midi1(value))
            }
            Message::Midi2ControlChange { number, value } => (number, ControlValue::Midi2(value)),
            _ => return None,
        };
        matches!(
            number,
            MOVE_CC | UNDO_CC | REDO_CC
                | TRACK_GAIN_CC | TRACK_PAN_CC
                | SCENE_SLOT_CC | SCENE_STORE_CC | SCENE_RECALL_CC | SCENE_QUEUE_CC
                | EDIT_SECTION_CC | SECTION_SCENE_CC | SECTION_JUMP_CC | CANCEL_SECTION_JUMP_CC
                | 76..=79 | 82..=84
                | SAVE_CC | EDIT_PATTERN_CC | ERASE_CC | TRACK_MUTE_CC | TRACK_SOLO_CC
                | COPY_TRACK_CC | COPY_PATTERN_CC | COPY_CC
        )
        .then_some((number, value))
    }

    pub fn recording_input(&self, message: Message) -> Option<(u8, u16)> {
        if !self.recorder.armed || !self.clock.is_running() {
            return None;
        }
        match message {
            Message::MpeMember {
                event: MemberEvent::NoteOff(note),
                ..
            } => Some((note, 0)),
            Message::MpeMember {
                event: MemberEvent::NoteOn { note, velocity },
                ..
            }
            | Message::NoteOn { note, velocity }
                if velocity <= 127 =>
            {
                Some((note, velocity_16(velocity)))
            }
            Message::Midi2NoteOn { note, velocity } => Some((note, velocity)),
            Message::NoteOff(note) | Message::Midi2NoteOff { note, .. } => Some((note, 0)),
            _ => None,
        }
    }

    pub fn record_from(&mut self, message: Message, note: u8, velocity: u16) {
        let channel = match message {
            Message::MpeMember { channel, .. } => channel,
            _ => 0,
        };
        let Some(owner) = self.recorder.source_channels.get_mut(usize::from(note)) else {
            return;
        };
        if velocity == 0 && channel != *owner {
            return;
        }
        *owner = channel;
        self.recorder
            .input(&mut self.tracks[self.recorder.selected], note, velocity);
    }

    pub fn resize_mpe_recording(&mut self, old: u8, active: u8) {
        if !self.recorder.armed {
            return;
        }
        let track = &mut self.tracks[self.recorder.selected];
        for note in 0..128 {
            let source = self.recorder.source_channels[note];
            if self.recorder.notes[note].is_some()
                && ((source > active && source <= old)
                    || (source == 0 && (old == 0 || active == 0)))
            {
                self.recorder.input(track, note as u8, 0);
            }
        }
    }

    fn reset_edit_controls(&mut self) {
        self.scenes.reset_controls();
        self.clock.cancel_section_jump();
        self.edit_section = None;
        self.save_held = false;
        self.erase_held = false;
        self.edit_track = None;
        self.edit_pattern = None;
        self.copy_track = None;
        self.copy_pattern = None;
        self.copy_held = false;
        self.move_held = false;
        self.undo_held = false;
        self.redo_held = false;
    }

    pub fn reset_input(&mut self) {
        self.reset_edit_controls();
        self.finish_recording();
    }

    pub fn finish_recording(&mut self) {
        self.recorder.finish(&mut self.tracks);
    }

    /// Copies the selected recording and returns both positions on success.
    fn copy_recording(&mut self) -> Result<(Location, Location), save::TransferError> {
        use save::TransferError;

        let (Some(track), Some(pattern), Some(target_track), Some(target_pattern)) = (
            self.edit_track,
            self.edit_pattern,
            self.copy_track,
            self.copy_pattern,
        ) else {
            return Err(TransferError::SelectSourceAndDestination);
        };
        if (track, pattern) == (target_track, target_pattern) {
            return Err(TransferError::SamePattern);
        }

        let destination = &self.tracks[target_track].recorded[target_pattern];
        if destination.iter().any(|step| step.len != 0) {
            return Err(TransferError::DestinationOccupied);
        }
        let Some(last) = self.tracks[track].recorded[pattern]
            .iter()
            .rposition(|step| step.len != 0)
        else {
            return Err(TransferError::SourceEmpty);
        };
        if last >= destination.len() {
            return Err(TransferError::DestinationTooShort);
        }

        // Validate the whole destination first. A copy edits only its
        // recorded layer and uses the same preallocated dirty queue as overdub.
        for step in 0..=last {
            let source = self.tracks[track].recorded[pattern][step];
            self.tracks[target_track].record_step(target_pattern, step, source);
        }
        Ok((
            Location { track, pattern },
            Location {
                track: target_track,
                pattern: target_pattern,
            },
        ))
    }

    fn edit_history(
        &mut self,
        routes: &mut [Route],
        redo: bool,
        before_note_off: impl FnOnce(&mut Route),
    ) -> save::HistoryResult {
        use save::HistoryResult;

        let Some(entry) = self.history.take(redo) else {
            return HistoryResult::Empty;
        };
        let (restore, erase) = entry.edit.changes(redo);
        let snapshot = self.history.snapshot(entry);
        // Recording may have changed either pattern since the original edit.
        // Validate both sides before modifying them so newer takes survive.
        if !restore.is_none_or(|at| self.tracks[at.track].recording_matches(at.pattern, &[]))
            || !erase.is_none_or(|at| self.tracks[at.track].recording_matches(at.pattern, snapshot))
        {
            self.history.discard(entry);
            return HistoryResult::Changed;
        }

        if let Some(at) = restore {
            for (step, &data) in snapshot.iter().enumerate() {
                self.tracks[at.track].record_step(at.pattern, step, data);
            }
        }
        if let Some(at) = erase {
            self.erase_recording(routes, at.track, at.pattern, before_note_off);
        }
        self.history.finish(entry, redo);
        HistoryResult::Applied
    }

    fn erase_recording(
        &mut self,
        routes: &mut [Route],
        track: usize,
        pattern: usize,
        before_note_off: impl FnOnce(&mut Route),
    ) {
        self.tracks[track].erase_pattern(pattern);
        if self.recorder.selected == track {
            self.recorder.forget_pattern(pattern);
        }
        self.tracks[track].release_recorded_pattern(&mut routes[track], pattern, before_note_off);
    }

    pub fn track_mix(&self, index: usize, effective_muted: bool) -> Option<TrackMixStatus> {
        let mix = self.tracks.get(index)?.mix;
        Some(TrackMixStatus {
            index,
            muted: mix.muted,
            solo: mix.solo,
            effective_muted,
            gain_db: mix.gain_db,
            pan: mix.pan,
        })
    }

    pub fn scene_status(&self) -> MixSceneStatus {
        self.scenes.status(
            self.edit_section,
            self.edit_section.and_then(|i| self.clock.section_scene(i)),
        )
    }

    pub fn playback_status(&self) -> PlaybackStatus {
        self.clock.playback_status()
    }

    fn update_mix(&self, routes: &mut [Route], mut render_before_change: impl FnMut(&mut Route)) {
        let any_solo = self.tracks.iter().any(|track| track.mix.solo);
        for (track, route) in self.tracks.iter().zip(routes) {
            let muted = track.mix.effective_muted(any_solo);
            let settings = track.mix.settings();
            if route.mix_gate.is_muted() != muted || route.mix_gate.settings() != settings {
                render_before_change(route);
                route.mix_gate.set(settings, muted);
            }
        }
    }

    fn apply_scene(
        &mut self,
        scene: mix::Scene,
        routes: &mut [Route],
        render_before_change: impl FnMut(&mut Route),
    ) {
        for (index, (track, mix)) in self.tracks.iter_mut().zip(scene).enumerate() {
            if track.mix != mix {
                track.mix = mix;
                self.mix_dirty |= 1 << index;
            }
        }
        // Compute solo membership from the complete scene before changing any route.
        self.update_mix(routes, render_before_change);
    }

    pub fn apply_control(
        &mut self,
        routes: &mut [Route],
        number: u8,
        value: ControlValue,
        render_before_change: impl FnMut(&mut Route),
    ) {
        match number {
            76 => {
                self.clock.set_running(value.is_on());
                if !value.is_on() && !self.clock.uses_midi_clock() {
                    self.release(routes);
                }
            }
            77 => self.clock.select_pattern(value.selector() as usize),
            78 => self.clock.set_bpm(30.0 + 270.0 * value.unit()),
            79 => self.clock.set_swing(0.75 * value.unit()),
            82 if value.is_on() => self.clock.select_song(),
            83 => {
                let selected = usize::from(value.selector());
                self.edit_track = (selected < self.tracks.len()).then_some(selected);
                if self.edit_track.is_some() && self.recorder.selected != selected {
                    self.finish_recording();
                    self.recorder.selected = selected;
                }
            }
            84 => {
                if !value.is_on() {
                    self.finish_recording();
                }
                self.recorder.armed = value.is_on();
            }
            SAVE_CC => {
                let pressed = value.is_on();
                if pressed && !self.save_held && !self.save_requested {
                    self.recorder.checkpoint(&mut self.tracks);
                    self.save_requested = true;
                }
                self.save_held = pressed;
            }
            EDIT_PATTERN_CC => {
                let pattern = usize::from(value.selector());
                self.edit_pattern = (pattern < self.tracks[0].recorded.len()).then_some(pattern);
            }
            ERASE_CC => {
                let pressed = value.is_on();
                if pressed
                    && !self.erase_held
                    && let (Some(track), Some(pattern)) = (self.edit_track, self.edit_pattern)
                {
                    self.history.record(
                        Edit::Erase(Location { track, pattern }),
                        &self.tracks[track].recorded[pattern],
                    );
                    self.erase_recording(routes, track, pattern, render_before_change);
                }
                self.erase_held = pressed;
            }
            TRACK_GAIN_CC | TRACK_PAN_CC | TRACK_MUTE_CC | TRACK_SOLO_CC => {
                if let Some(index) = self.edit_track {
                    let mix = &mut self.tracks[index].mix;
                    let old = *mix;
                    match number {
                        TRACK_GAIN_CC => {
                            let position = value.bipolar();
                            mix.gain_db = position * if position < 0.0 { 60.0 } else { 12.0 };
                        }
                        TRACK_PAN_CC => mix.pan = value.bipolar(),
                        TRACK_MUTE_CC => mix.muted = value.is_on(),
                        _ => mix.solo = value.is_on(),
                    }
                    if *mix != old {
                        self.mix_dirty |= 1 << index;
                        self.update_mix(routes, render_before_change);
                    }
                }
            }
            SCENE_SLOT_CC => self.scenes.select(usize::from(value.selector())),
            SCENE_STORE_CC => self.scenes.capture(value.is_on(), &self.tracks),
            SCENE_RECALL_CC => {
                if let Some(scene) = self.scenes.recall(value.is_on()) {
                    self.apply_scene(scene, routes, render_before_change);
                }
            }
            SCENE_QUEUE_CC => self.scenes.queue(usize::from(value.selector())),
            SECTION_JUMP_CC => self.clock.queue_section(usize::from(value.selector())),
            CANCEL_SECTION_JUMP_CC if value.is_on() => self.clock.cancel_section_jump(),
            EDIT_SECTION_CC => {
                let index = usize::from(value.selector());
                self.edit_section = (index < self.clock.section_count()).then_some(index);
            }
            SECTION_SCENE_CC => {
                let slot = value.selector();
                if let Some(index) = self.edit_section
                    && (slot == 127 || self.scenes.contains(usize::from(slot)))
                    && self
                        .clock
                        .set_section_scene(index, (slot != 127).then_some(slot))
                {
                    self.assignments_dirty |= 1u128 << index;
                }
            }
            COPY_TRACK_CC => {
                let track = usize::from(value.selector());
                self.copy_track = (track < self.tracks.len()).then_some(track);
            }
            COPY_PATTERN_CC => {
                let pattern = usize::from(value.selector());
                self.copy_pattern = (pattern < self.tracks[0].recorded.len()).then_some(pattern);
            }
            COPY_CC | MOVE_CC => {
                let moving = number == MOVE_CC;
                let pressed = value.is_on();
                let held = if moving {
                    &mut self.move_held
                } else {
                    &mut self.copy_held
                };
                let was_held = std::mem::replace(held, pressed);
                if pressed && !was_held {
                    let result = self.copy_recording().map(|(source, target)| {
                        let edit = if moving {
                            Edit::Move { source, target }
                        } else {
                            Edit::Copy(target)
                        };
                        self.history
                            .record(edit, &self.tracks[source.track].recorded[source.pattern]);
                        if moving {
                            self.erase_recording(
                                routes,
                                source.track,
                                source.pattern,
                                render_before_change,
                            );
                        }
                    });
                    self.transfer_result = Some((moving, result));
                }
            }
            UNDO_CC | REDO_CC => {
                let redo = number == REDO_CC;
                let pressed = value.is_on();
                let held = if redo {
                    &mut self.redo_held
                } else {
                    &mut self.undo_held
                };
                let was_held = std::mem::replace(held, pressed);
                if pressed && !was_held {
                    self.history_result =
                        Some((redo, self.edit_history(routes, redo, render_before_change)));
                }
            }
            _ => {}
        }
    }

    /// Bounded work per audio block. A full queue leaves changes pending.
    pub fn service_save(&mut self) {
        let mut budget = UPDATES_PER_BLOCK;
        // Continuous fader gestures only need their latest target when a save is requested.
        if self.save_requested {
            while self.mix_dirty != 0 && budget > 0 {
                let index = self.mix_dirty.trailing_zeros() as usize;
                let update = save::Update::Mix {
                    track: index,
                    mix: self.tracks[index].mix,
                };
                if self.saver.updates.push(update).is_err() {
                    return;
                }
                self.mix_dirty &= !(1 << index);
                budget -= 1;
            }
            if self.mix_dirty != 0 || !self.scenes.flush(&mut self.saver, &mut budget) {
                return;
            }
            while self.assignments_dirty != 0 {
                if budget == 0 {
                    return;
                }
                let index = self.assignments_dirty.trailing_zeros() as usize;
                let update = save::Update::SectionScene {
                    index,
                    scene: self.clock.section_scene(index),
                };
                if self.saver.updates.push(update).is_err() {
                    return;
                }
                self.assignments_dirty &= !(1u128 << index);
                budget -= 1;
            }
        }
        for (index, track) in self.tracks.iter_mut().enumerate() {
            while let Some(&(pattern, step)) = track.pending.front() {
                if budget == 0 {
                    return;
                }
                let data = &mut track.recorded[pattern][step];
                let message = save::Update::Step {
                    track: index,
                    pattern,
                    step,
                    data: *data,
                };
                if self.saver.updates.push(message).is_err() {
                    return;
                }
                data.dirty = false;
                track.pending.pop_front();
                budget -= 1;
            }
        }
        // FIFO establishes the snapshot boundary after all preceding changes.
        if self.save_requested && self.saver.request() {
            self.save_requested = false;
        }
        if let Some((moving, result)) = self.transfer_result
            && self
                .saver
                .updates
                .push(save::Update::TransferResult { moving, result })
                .is_ok()
        {
            self.transfer_result = None;
        }
        if let Some((redo, result)) = self.history_result
            && self
                .saver
                .updates
                .push(save::Update::HistoryResult { redo, result })
                .is_ok()
        {
            self.history_result = None;
        }
    }

    pub fn release(&mut self, routes: &mut [Route]) {
        self.finish_recording();
        for (track, route) in self.tracks.iter_mut().zip(routes) {
            track.clear(route);
        }
    }

    pub fn stop_on_input_loss(&mut self, routes: &mut [Route]) {
        self.reset_edit_controls();
        if self.clock.uses_midi_clock() {
            self.disconnected(routes);
        } else {
            self.finish_recording();
        }
    }

    pub fn disconnected(&mut self, routes: &mut [Route]) {
        self.clock.midi_disconnected();
        self.release(routes);
    }

    pub fn advance(
        &mut self,
        routes: &mut [Route],
        frame: usize,
        mono: &mut [f32],
        scratch: &mut [StereoFrame],
        mix: &mut [StereoFrame64],
    ) {
        while let Some((offset, _)) = self.clock.next_step(frame.saturating_sub(self.cursor)) {
            self.cursor += offset;
            self.emit(routes, self.cursor, mono, scratch, mix);
        }
        self.cursor = self.cursor.max(frame);
    }

    pub fn transport(
        &mut self,
        routes: &mut [Route],
        message: Transport,
        frame: usize,
        mono: &mut [f32],
        scratch: &mut [StereoFrame],
        mix: &mut [StereoFrame64],
    ) {
        let step = self.clock.transport(message).is_some();
        if step {
            self.emit(routes, frame, mono, scratch, mix);
        } else if self.clock.uses_midi_clock()
            && matches!(
                message,
                Transport::Start | Transport::Stop | Transport::SongPosition(_)
            )
        {
            for route in routes.iter_mut() {
                route.render_to(frame, mono, scratch, mix);
            }
            self.release(routes);
        }
    }

    fn emit(
        &mut self,
        routes: &mut [Route],
        frame: usize,
        mono: &mut [f32],
        scratch: &mut [StereoFrame],
        mix: &mut [StereoFrame64],
    ) {
        let position = self.clock.last_step();
        if let Some((_, step)) = position
            && let Some(scene) = self
                .scenes
                .scene_for_step(step == 0, self.clock.last_step_scene())
        {
            self.apply_scene(scene, routes, |route| {
                route.render_to(frame, mono, scratch, mix)
            });
        }
        for (track, route) in self.tracks.iter_mut().zip(routes) {
            track.step(route, position, frame, mono, scratch, mix);
        }
        // Record after playback so a fresh note is only heard from the live
        // instrument on this pass. The next visit to the step plays the loop.
        if self.recorder.armed {
            if let Some((pattern, step)) = position {
                self.recorder
                    .step(&mut self.tracks[self.recorder.selected], pattern, step);
            } else {
                self.finish_recording();
            }
        }
    }
}
