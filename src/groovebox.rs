//! Startup preparation and frame-aligned scheduling of dedicated sequencer routes.

use super::{Route, SoundOptions, StereoFrame, StereoFrame64};
use raspberry_pi_synth::{
    PolySynth,
    audio::MixGate,
    effects::CompressorSettings,
    instruments::InstrumentKind,
    midi::{ControlValue, MemberEvent, MemberExpression, Message, MpeZone, Transport},
    preset::{self, Patch},
    rhythm::{ClockSource, PlaybackStatus, Sequence, Sequencer, Song},
    sampler::BankCache,
    ump::RouteAddress,
};
use serde::{Deserialize, Serialize};

#[path = "groovebox/expression.rs"]
mod expression;
use expression::{Curve, TICKS, Window};
#[path = "groovebox/pedal.rs"]
mod pedal;
use pedal::PedalLane;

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
    #[serde(default, skip_serializing_if = "RecordingTiming::is_grid")]
    recording_timing: RecordingTiming,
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

#[derive(Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum RecordingTiming {
    #[default]
    Grid,
    AsPlayed,
}

impl RecordingTiming {
    fn is_grid(&self) -> bool {
        *self == Self::Grid
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct TrackSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    compressor: Option<CompressorSettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    compressor_db: Option<f64>,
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
    #[serde(default)]
    notes: Vec<RecordedNote>,
    #[serde(default, skip_serializing_if = "PedalLane::is_empty")]
    pedal: PedalLane,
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
// Shared limit for loading and writing a song, including expressive recordings.
const MAX_MANIFEST_BYTES: u64 = 64 * 1024 * 1024;
const MOVE_CC: u8 = 9;
const UNDO_CC: u8 = 12;
const REDO_CC: u8 = 13;
const UNDO_TAKE_CC: u8 = 46;
const REDO_TAKE_CC: u8 = 47;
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
    #[serde(default, skip_serializing_if = "is_zero")]
    member: u8,
    #[serde(default, skip_serializing_if = "Curve::is_empty")]
    expression: Curve,
    note: u8,
    velocity: u16,
    gate_steps: u8,
    #[serde(default, skip_serializing_if = "is_zero")]
    onset_fraction: u8,
    // Zero is the end boundary of the final step (the legacy whole-step gate).
    #[serde(default, skip_serializing_if = "is_zero")]
    release_fraction: u8,
}

const MAX_GATE_TICKS: u16 = 128 * TICKS;

fn held_ticks(start: u64, end: u64) -> u16 {
    end.saturating_sub(start)
        .clamp(1, u64::from(MAX_GATE_TICKS)) as u16
}

impl RecordedNote {
    fn same_onset(&self, member: u8, note: u8, fraction: u8) -> bool {
        (self.member, self.note, self.onset_fraction) == (member, note, fraction)
    }

    fn end_tick(&self) -> u16 {
        u16::from(self.onset_fraction) + self.gate_ticks()
    }

    fn gate_ticks(&self) -> u16 {
        let end = u16::from(self.gate_steps) * TICKS;
        if self.release_fraction == 0 {
            end
        } else {
            end - TICKS + u16::from(self.release_fraction)
        }
    }

    fn set_duration(&mut self, ticks: u16) -> bool {
        // A control change arriving in the same tick as Note Off plays before release.
        let duration = ticks.max(self.expression.minimum_duration());
        let steps = duration.div_ceil(TICKS) as u8;
        let fraction = (duration % TICKS) as u8;
        let changed = (self.gate_steps, self.release_fraction) != (steps, fraction);
        self.gate_steps = steps;
        self.release_fraction = fraction;
        changed
    }
}

fn is_zero(value: &u8) -> bool {
    *value == 0
}

#[derive(Clone, Copy, Default)]
struct RecordedStep {
    pedal: PedalLane,
    notes: [RecordedNote; STEP_NOTES],
    len: usize,
    grid_keys: u128,
}

impl RecordedStep {
    fn is_empty(&self) -> bool {
        self.len == 0 && self.pedal.is_empty()
    }
    fn insert(&mut self, hit: RecordedNote) -> bool {
        if let Some(old) = self.notes[..self.len]
            .iter_mut()
            .find(|old| old.same_onset(hit.member, hit.note, hit.onset_fraction))
        {
            *old = hit;
            true
        } else if self.len < STEP_NOTES {
            self.notes[self.len] = hit;
            self.len += 1;
            if hit.onset_fraction == 0 {
                self.grid_keys |= 1 << hit.note;
            }
            true
        } else {
            false
        }
    }

    fn set_gate(&mut self, member: u8, note: u8, fraction: u8, ticks: u16) -> bool {
        self.notes[..self.len]
            .iter_mut()
            .find(|hit| hit.same_onset(member, note, fraction))
            .is_some_and(|hit| hit.set_duration(ticks))
    }
}

#[derive(Clone, Copy)]
struct Onset {
    pattern: usize,
    step: usize,
    fraction: u8,
}

impl Onset {
    fn set_gate(self, track: &mut Track, member: u8, note: u8, duration: u16) {
        track.edit_capture(self.pattern, self.step, |data| {
            data.set_gate(member, note, self.fraction, duration)
        });
    }

    fn insert(self, track: &mut Track, mut hit: RecordedNote, duration: u16) -> bool {
        hit.onset_fraction = self.fraction;
        hit.set_duration(duration);
        let accepted = track.edit_capture(self.pattern, self.step, |data| data.insert(hit));
        if !accepted {
            track.capacity_rejections = track.capacity_rejections.saturating_add(1);
        }
        accepted
    }
}

#[derive(Clone, Copy)]
enum Capture {
    Waiting {
        velocity: u16,
        released_after: Option<u16>,
        revision: u64,
        expression: Curve,
    },
    Held(Onset),
}

#[derive(Clone, Copy)]
pub(super) enum KeyEvent {
    On(u16),
    Off,
}

struct Recorder {
    timing: RecordingTiming,
    selected: usize,
    armed: bool,
    notes: Vec<Option<Capture>>,
    active: [u128; 16],
    started_at: Vec<u64>,
    down_counts: Vec<u32>,
}

impl Recorder {
    fn new(timing: RecordingTiming) -> Self {
        Self {
            timing,
            selected: 0,
            armed: false,
            notes: vec![None; 16 * 128],
            active: [0; 16],
            started_at: vec![0; 16 * 128],
            down_counts: vec![0; 16 * 128],
        }
    }

    // Copy the masks so iteration can retire captures without scanning 2048 slots.
    fn keys(&self) -> impl Iterator<Item = (u8, u8, usize)> + use<> {
        self.active
            .into_iter()
            .enumerate()
            .flat_map(|(member, keys)| {
                pitches(keys)
                    .map(move |note| (member as u8, note, member * 128 + usize::from(note)))
            })
    }

    fn checkpoint(&self, tracks: &mut [Track], tick: u64) {
        for (member, note, index) in self.keys() {
            if let Some(Capture::Held(onset)) = self.notes[index] {
                let duration = held_ticks(self.started_at[index], tick);
                onset.set_gate(&mut tracks[self.selected], member, note, duration);
            }
        }
    }

    fn finish(&mut self, tracks: &mut [Track], tick: u64) {
        self.checkpoint(tracks, tick);
        for (_, _, index) in self.keys() {
            self.notes[index] = None;
        }
        self.active.fill(0);
        self.down_counts.fill(0);
    }

    fn input(
        &mut self,
        track: &mut Track,
        member: u8,
        note: u8,
        event: KeyEvent,
        state: MemberExpression,
        tick: u64,
        onset: Option<Onset>,
    ) {
        if member > 15 || note > 127 {
            return;
        }
        let key = usize::from(member) * 128 + usize::from(note);
        // Like the live voice pool, match Note Off to the oldest outstanding press.
        match event {
            KeyEvent::On(_) => self.down_counts[key] = self.down_counts[key].saturating_add(1),
            KeyEvent::Off => {
                self.down_counts[key] = self.down_counts[key].saturating_sub(1);
                if self.down_counts[key] != 0 {
                    return;
                }
            }
        }
        let capture = &mut self.notes[key];
        let mask = &mut self.active[usize::from(member)];
        let duration = held_ticks(self.started_at[key], tick);
        if let Some(Capture::Held(previous)) = *capture {
            previous.set_gate(track, member, note, duration);
            *capture = None;
            *mask &= !(1 << note);
        }
        if let KeyEvent::On(velocity) = event {
            *mask |= 1 << note;
            self.started_at[key] = tick;
            let mut expression = Curve::default();
            if member != 0 {
                expression.push(0, state);
            }
            if let Some(onset) = onset {
                let hit = RecordedNote {
                    member,
                    expression,
                    note,
                    velocity,
                    ..Default::default()
                };
                *capture = onset
                    .insert(track, hit, TICKS)
                    .then_some(Capture::Held(onset));
                if capture.is_none() {
                    *mask &= !(1 << note);
                }
                return;
            }
            *capture = Some(Capture::Waiting {
                expression,
                velocity,
                released_after: None,
                revision: track.recording_revision,
            });
        } else if let Some(Capture::Waiting { released_after, .. }) = capture {
            released_after.get_or_insert(duration);
        }
    }

    fn release_members(&mut self, track: &mut Track, tick: u64, matches: impl Fn(u8) -> bool) {
        for member in 0..16u8 {
            if matches(member) {
                let start = usize::from(member) * 128;
                self.down_counts[start..start + 128].fill(0);
                for note in pitches(self.active[usize::from(member)]) {
                    self.input(
                        track,
                        member,
                        note,
                        KeyEvent::Off,
                        MemberExpression::default(),
                        tick,
                        None,
                    );
                }
            }
        }
    }

    fn forget_pattern(&mut self, pattern: usize) {
        for (member, note, index) in self.keys() {
            let capture = &mut self.notes[index];
            if matches!(capture, Some(Capture::Held(onset)) if onset.pattern == pattern) {
                *capture = None;
                self.active[usize::from(member)] &= !(1 << note);
            }
        }
    }

    fn expression(&mut self, track: &mut Track, member: u8, state: MemberExpression, tick: u64) {
        let mut keys = self.active[usize::from(member)];
        while keys != 0 {
            let note = keys.trailing_zeros() as u8;
            keys &= keys - 1;
            let key = usize::from(member) * 128 + usize::from(note);
            let offset = tick.saturating_sub(self.started_at[key]);
            if offset >= 128 * u64::from(TICKS) {
                continue;
            }
            match &mut self.notes[key] {
                Some(Capture::Waiting {
                    expression,
                    released_after: None,
                    ..
                }) => {
                    expression.push(offset as u16, state);
                }
                Some(Capture::Held(onset)) => {
                    track.edit_capture(onset.pattern, onset.step, |data| {
                        let Some(hit) = data.notes[..data.len]
                            .iter_mut()
                            .find(|hit| hit.same_onset(member, note, onset.fraction))
                        else {
                            return false;
                        };
                        if !hit.expression.push(offset as u16, state) {
                            return false;
                        }
                        hit.set_duration(hit.gate_ticks());
                        true
                    });
                }
                _ => {}
            }
        }
    }

    fn step(&mut self, track: &mut Track, pattern: usize, step: usize, tick: u64) {
        for (member, note, index) in self.keys() {
            let capture = &mut self.notes[index];
            match *capture {
                Some(Capture::Waiting {
                    velocity,
                    released_after,
                    revision,
                    expression,
                }) => {
                    // A press waiting for the next step must not restore an
                    // erased pattern. Presses landing in other patterns survive.
                    if revision < track.erased_at[pattern] {
                        *capture = None;
                        self.active[usize::from(member)] &= !(1 << note);
                        continue;
                    }
                    let onset = Onset {
                        pattern,
                        step,
                        fraction: 0,
                    };
                    let hit = RecordedNote {
                        member,
                        expression,
                        note,
                        velocity,
                        ..RecordedNote::default()
                    };
                    let accepted = onset.insert(track, hit, released_after.unwrap_or(TICKS));
                    *capture = if accepted && released_after.is_none() {
                        Some(Capture::Held(onset))
                    } else {
                        None
                    };
                }
                Some(Capture::Held(onset)) => {
                    if held_ticks(self.started_at[index], tick) == MAX_GATE_TICKS {
                        onset.set_gate(track, member, note, MAX_GATE_TICKS);
                        *capture = None;
                    }
                }
                None => {}
            }
            if capture.is_none() {
                self.active[usize::from(member)] &= !(1 << note);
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
    release_fraction: u8,
    recorded_pattern: Option<u8>,
}

#[derive(Clone, Copy)]
struct LoopVoice {
    hit: RecordedNote,
    pattern: u8,
    elapsed: u8,
    started: u64,
    next_point: usize,
}

impl LoopVoice {
    fn release_fraction(&self) -> Option<u16> {
        let end = self.hit.end_tick();
        (end / TICKS == u16::from(self.elapsed) && end % TICKS != 0).then_some(end % TICKS)
    }

    fn next_expression(&self) -> Option<(u16, MemberExpression)> {
        let (offset, value) = self.hit.expression.point(self.next_point)?;
        let tick = u16::from(self.hit.onset_fraction) + offset;
        (tick / TICKS == u16::from(self.elapsed)).then_some((tick % TICKS, value))
    }

    fn next_fraction(&self) -> Option<u16> {
        self.next_expression()
            .map(|(fraction, _)| fraction)
            .or_else(|| self.release_fraction())
    }
}

fn pitches(mut keys: u128) -> impl Iterator<Item = u8> {
    std::iter::from_fn(move || {
        if keys == 0 {
            return None;
        }
        let note = keys.trailing_zeros() as u8;
        keys &= keys - 1;
        Some(note)
    })
}

fn release_loop_voice(route: &mut Route, slot: usize, note: u8) {
    route.synth.apply_midi(Message::MpeMember {
        channel: (slot + 1) as u8,
        event: MemberEvent::NoteOff(note),
    });
}

// Flipping a take selects the other version of every touched step with one
// mask per pattern. Large expression recordings never get copied by that CC.
struct RecordedPattern {
    versions: [Vec<RecordedStep>; 2],
    selected: u128,
    dirty: u128,
    alternate_pedal: u128,
}

impl RecordedPattern {
    fn len(&self) -> usize {
        self.versions[0].len()
    }

    fn iter(&self) -> impl DoubleEndedIterator<Item = &RecordedStep> + ExactSizeIterator {
        (0..self.len()).map(|step| &self[step])
    }

    fn remember(&mut self, step: usize, before: RecordedStep) {
        let mask = 1u128 << step;
        let other = usize::from(self.selected & mask == 0);
        self.versions[other][step] = before;
        if before.pedal.is_empty() {
            self.alternate_pedal &= !mask;
        } else {
            self.alternate_pedal |= mask;
        }
    }
}

impl std::ops::Index<usize> for RecordedPattern {
    type Output = RecordedStep;
    fn index(&self, step: usize) -> &RecordedStep {
        &self.versions[usize::from(self.selected & (1 << step) != 0)][step]
    }
}

impl std::ops::IndexMut<usize> for RecordedPattern {
    fn index_mut(&mut self, step: usize) -> &mut RecordedStep {
        &mut self.versions[usize::from(self.selected & (1 << step) != 0)][step]
    }
}

struct Track {
    pedal_steps: Vec<u128>,
    pending_pedal: PedalLane,
    pedal_down: bool,
    pedal_position: Option<(usize, usize)>,
    take: Take,
    capacity_rejections: u64,
    patterns: Vec<Vec<Vec<Note>>>,
    recorded: Vec<RecordedPattern>,
    pending: VecDeque<usize>,
    gates: [Gate; 128],
    // Only ordinary notes with a release due inside the current step.
    fractional_gates: u128,
    // Snapshot delayed onsets at the boundary, so overdubs play on the next pass.
    // At most STEP_NOTES, ordered latest first for constant-time removal.
    scheduled: Vec<(u8, RecordedNote)>,
    loop_voices: [Option<LoopVoice>; STEP_NOTES],
    next_fraction: Option<u16>,
    voice_order: u64,
    recording_revision: u64,
    erased_at: Vec<u64>,
    held: usize,
    one_shot: bool,
    mix: TrackMix,
}

struct Take {
    armed_id: u64,
    id: u64,
    conflict: bool,
    touched: Vec<u128>,
}

impl Track {
    fn edit_capture(
        &mut self,
        pattern: usize,
        step: usize,
        edit: impl FnOnce(&mut RecordedStep) -> bool,
    ) -> bool {
        let first =
            self.take.id != self.take.armed_id || self.take.touched[pattern] & (1 << step) == 0;
        let previous = first.then(|| self.recorded[pattern][step]);
        if !self.modify_step(pattern, step, edit) {
            return false;
        }
        if self.take.armed_id != 0
            && let Some(previous) = previous
        {
            if self.take.id != self.take.armed_id {
                self.take.id = self.take.armed_id;
                self.take.touched.fill(0);
                self.take.conflict = false;
            }
            self.recorded[pattern].remember(step, previous);
            self.take.touched[pattern] |= 1 << step;
        }
        true
    }

    fn edit_recorded(
        &mut self,
        pattern: usize,
        step: usize,
        edit: impl FnOnce(&mut RecordedStep) -> bool,
    ) -> bool {
        let changed = self.modify_step(pattern, step, edit);
        if changed && self.take.touched[pattern] & (1 << step) != 0 {
            self.take.conflict = true;
        }
        changed
    }

    fn modify_step(
        &mut self,
        pattern: usize,
        step: usize,
        edit: impl FnOnce(&mut RecordedStep) -> bool,
    ) -> bool {
        let data = &mut self.recorded[pattern][step];
        if !edit(data) {
            return false;
        }
        if data.pedal.is_empty() {
            self.pedal_steps[pattern] &= !(1 << step);
        } else {
            self.pedal_steps[pattern] |= 1 << step;
        }
        self.mark_dirty(pattern, 1 << step);
        true
    }

    fn mark_dirty(&mut self, pattern: usize, mask: u128) {
        if self.recorded[pattern].dirty == 0 {
            self.pending.push_back(pattern);
        }
        self.recorded[pattern].dirty |= mask;
    }

    fn record_step(&mut self, pattern: usize, step: usize, source: RecordedStep) {
        if !source.is_empty() {
            self.edit_recorded(pattern, step, |data| {
                *data = source;
                true
            });
        }
    }

    fn recording_matches(&self, pattern: usize, expected: &[RecordedStep]) -> bool {
        let recording = &self.recorded[pattern];
        expected.len() <= recording.len()
            && recording.iter().zip(expected).all(|(actual, expected)| {
                actual.notes[..actual.len] == expected.notes[..expected.len]
                    && actual.pedal == expected.pedal
            })
            && recording
                .iter()
                .skip(expected.len())
                .all(RecordedStep::is_empty)
    }

    fn erase_pattern(&mut self, pattern: usize) {
        self.recording_revision += 1;
        self.erased_at[pattern] = self.recording_revision;
        for step in 0..self.recorded[pattern].len() {
            self.edit_recorded(pattern, step, |data| {
                if data.is_empty() {
                    return false;
                }
                data.len = 0;
                data.pedal = PedalLane::default();
                data.grid_keys = 0;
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
        let mut before_note_off = Some(before_note_off);
        if self
            .pedal_position
            .is_some_and(|(current, _)| current == pattern)
        {
            if self.pedal_down
                && let Some(render) = before_note_off.take()
            {
                render(route);
            }
            self.set_pedal(route, false);
            self.pending_pedal = PedalLane::default();
            self.pedal_position = None;
        }
        self.scheduled
            .retain(|(source, _)| usize::from(*source) != pattern);
        for (slot, voice) in self.loop_voices.iter_mut().enumerate() {
            if let Some(playing) = voice
                && usize::from(playing.pattern) == pattern
            {
                if let Some(render) = before_note_off.take() {
                    render(route);
                }
                release_loop_voice(route, slot, playing.hit.note);
                *voice = None;
            }
        }
        for (note, gate) in self.gates.iter_mut().enumerate() {
            if gate.recorded_pattern == Some(pattern as u8) {
                if let Some(render) = before_note_off.take() {
                    render(route);
                }
                *gate = Gate::default();
                self.fractional_gates &= !(1 << note);
                route.apply_instrument_midi(Message::NoteOff(note as u8));
                self.held -= 1;
            }
        }
        self.refresh_fraction();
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
        // A transport discontinuity may leave the preceding window incomplete.
        self.scheduled.clear();
        self.pending_pedal =
            position.map_or_else(PedalLane::default, |(p, s)| self.recorded[p][s].pedal);
        let entry = position.is_none_or(|(p, s)| {
            self.pedal_position != s.checked_sub(1).map(|prev| (p, prev)) || s == 0
        });
        let boundary_pedal = self.pending_pedal.pop_at(0).or_else(|| {
            entry.then(|| {
                position
                    .and_then(|(p, s)| {
                        let all = self.pedal_steps[p];
                        let prior = all & ((1u128 << s) - 1);
                        let mask = if prior != 0 { prior } else { all };
                        if mask == 0 {
                            None
                        } else {
                            self.recorded[p][127 - mask.leading_zeros() as usize]
                                .pedal
                                .last_value()
                        }
                    })
                    .unwrap_or(false)
            })
        });
        self.pedal_position = position;
        if let Some(down) = boundary_pedal
            && self.pedal_down != down
        {
            route.render_to(frame, mono, scratch, mix);
            self.set_pedal(route, down);
        }
        for (slot, voice) in self.loop_voices.iter_mut().enumerate() {
            let Some(playing) = voice else {
                continue;
            };
            playing.elapsed += 1;
            if position.is_none() || u16::from(playing.elapsed) * TICKS >= playing.hit.end_tick() {
                route.render_to(frame, mono, scratch, mix);
                release_loop_voice(route, slot, playing.hit.note);
                *voice = None;
            }
        }
        let notes: &[Note] = position.map_or(&[], |(pattern, step)| &self.patterns[pattern][step]);
        let recorded = position.map_or_else(RecordedStep::default, |(pattern, step)| {
            self.recorded[pattern][step]
        });
        if self.held == 0 && notes.is_empty() && recorded.len == 0 {
            return;
        }

        self.fractional_gates = 0;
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
                } else if gate.remaining == 1 && gate.release_fraction != 0 {
                    self.fractional_gates |= 1 << key;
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
            .filter(|hit| recorded.grid_keys & (1 << hit.note) == 0)
            .take(STEP_NOTES - len)
        {
            hits[len] = RecordedNote {
                note: hit.note,
                velocity: velocity_16(hit.velocity),
                gate_steps: hit.gate_steps,
                ..RecordedNote::default()
            };
            len += 1;
        }
        let pattern = position.map(|(pattern, _)| pattern as u8);
        for (index, &hit) in hits[..len].iter().enumerate() {
            let recorded_pattern = if index < recorded.len { pattern } else { None };
            if hit.onset_fraction != 0
                && let Some(source) = recorded_pattern
            {
                let index = self
                    .scheduled
                    .partition_point(|(_, other)| other.onset_fraction > hit.onset_fraction);
                self.scheduled.insert(index, (source, hit));
                continue;
            }
            self.trigger(route, hit, recorded_pattern);
        }
    }

    fn refresh_fraction(&mut self) {
        self.next_fraction = self
            .loop_voices
            .iter()
            .flatten()
            .filter_map(LoopVoice::next_fraction)
            .chain(self.pending_pedal.first().map(u16::from))
            .chain(
                self.scheduled
                    .last()
                    .map(|(_, hit)| u16::from(hit.onset_fraction)),
            )
            .chain(
                pitches(self.fractional_gates)
                    .map(|note| u16::from(self.gates[usize::from(note)].release_fraction)),
            )
            .min();
    }

    fn play_substeps(
        &mut self,
        route: &mut Route,
        window: Window,
        block_start: u64,
        until: usize,
        finish: bool,
        mono: &mut [f32],
        scratch: &mut [StereoFrame],
        mix: &mut [StereoFrame64],
    ) {
        while let Some(fraction) = self.next_fraction {
            if fraction >= window.end {
                break;
            }
            let due = window.frame(fraction).saturating_sub(block_start) as usize;
            if !finish && due >= until {
                break;
            }
            route.render_to(due.min(until), mono, scratch, mix);
            if let Some(down) = self.pending_pedal.pop_at(fraction as u8) {
                self.set_pedal(route, down);
            }
            for note in pitches(self.fractional_gates) {
                let gate = &mut self.gates[usize::from(note)];
                if u16::from(gate.release_fraction) == fraction {
                    route.apply_instrument_midi(Message::NoteOff(note));
                    *gate = Gate::default();
                    self.fractional_gates &= !(1 << note);
                    self.held -= 1;
                }
            }
            for (slot, lane) in self.loop_voices.iter_mut().enumerate() {
                let Some(voice) = lane else {
                    continue;
                };
                if voice.release_fraction() == Some(fraction) {
                    release_loop_voice(route, slot, voice.hit.note);
                    *lane = None;
                } else if let Some((point_fraction, value)) = voice.next_expression()
                    && point_fraction == fraction
                {
                    route.synth.set_member_expression((slot + 1) as u8, value);
                    voice.next_point += 1;
                }
            }
            while self
                .scheduled
                .last()
                .is_some_and(|(_, hit)| u16::from(hit.onset_fraction) == fraction)
            {
                let (pattern, hit) = self.scheduled.pop().expect("scheduled onset");
                self.trigger(route, hit, Some(pattern));
            }
            self.refresh_fraction();
        }
    }

    fn trigger(&mut self, route: &mut Route, hit: RecordedNote, recorded_pattern: Option<u8>) {
        if self.one_shot {
            if let Some(instrument) = &mut route.instrument {
                instrument.trigger_sample(hit.note, f64::from(hit.velocity) / 65_535.0);
            }
            return;
        }
        if let Some(pattern) = recorded_pattern
            && let Some((0, initial)) = hit.expression.point(0)
            && route.instrument.is_none()
        {
            // Each playback voice has a private expression lane, including unisons.
            let (slot, _) = self
                .loop_voices
                .iter()
                .enumerate()
                .min_by_key(|(_, voice)| match voice {
                    Some(playing)
                        if playing.hit.member == hit.member && playing.hit.note == hit.note =>
                    {
                        (0, 0)
                    }
                    None => (1, 0),
                    Some(playing) => (2, playing.started),
                })
                .expect("eight playback lanes");
            if let Some(previous) = self.loop_voices[slot] {
                release_loop_voice(route, slot, previous.hit.note);
            }
            let lane = (slot + 1) as u8;
            route.synth.set_member_expression(lane, initial);
            route.synth.member_note_on_16(lane, hit.note, hit.velocity);
            self.voice_order += 1;
            self.loop_voices[slot] = Some(LoopVoice {
                hit,
                pattern,
                started: self.voice_order,
                elapsed: 0,
                next_point: 1,
            });
            return;
        }
        let gate = &mut self.gates[usize::from(hit.note)];
        if gate.remaining != 0 {
            route.apply_instrument_midi(Message::NoteOff(hit.note));
        } else {
            self.held += 1;
        }
        self.fractional_gates &= !(1 << hit.note);
        let end = hit.end_tick();
        if end < TICKS {
            self.fractional_gates |= 1 << hit.note;
        }
        *gate = Gate {
            remaining: end.div_ceil(TICKS) as u8,
            release_fraction: (end % TICKS) as u8,
            recorded_pattern,
        };
        route.apply_instrument_midi(Message::Midi2NoteOn {
            note: hit.note,
            velocity: hit.velocity,
        });
    }

    fn set_pedal(&mut self, route: &mut Route, down: bool) {
        if self.pedal_down != down {
            route.apply_instrument_midi(Message::ControlChange {
                number: 64,
                value: if down { 127 } else { 0 },
            });
            self.pedal_down = down;
        }
    }

    fn clear(&mut self, route: &mut Route) {
        self.set_pedal(route, false);
        self.pedal_position = None;
        self.pending_pedal = PedalLane::default();
        self.next_fraction = None;
        self.scheduled.clear();
        self.fractional_gates = 0;
        for (slot, voice) in self.loop_voices.iter_mut().enumerate() {
            if let Some(playing) = voice.take() {
                release_loop_voice(route, slot, playing.hit.note);
            }
        }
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
    input_pedal: bool,
    waiting_pedal: Option<bool>,
    take_serial: u64,
    last_take: Option<(u64, bool)>,
    take_button: [bool; 2],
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
    block_start: u64,
    block_end: u64,
    step_tick: u64,
    window: Option<Window>,
}

impl Groovebox {
    pub fn load(
        path: &Path,
        rate: u32,
        group: u8,
        fallback: Patch,
        banks: &mut BankCache,
    ) -> Result<(Self, Vec<Route>), Box<dyn Error>> {
        let (song, routes, _) = Self::prepare(path, rate, group, fallback, banks, None)?;
        Ok((song, routes))
    }

    pub fn prepare(
        path: &Path,
        rate: u32,
        group: u8,
        fallback: Patch,
        banks: &mut BankCache,
        export_repeats: Option<u32>,
    ) -> Result<(Self, Vec<Route>, u64), Box<dyn Error>> {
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
        if let Some(mut song) = manifest.song.clone() {
            for (index, section) in song.sections.iter().enumerate() {
                if let Some(slot) = section.mix_scene
                    && !scenes.contains(usize::from(slot))
                {
                    return Err(
                        format!("song section {index} refers to missing mix scene {slot}").into(),
                    );
                }
            }
            if export_repeats.is_some() {
                song.looping = true;
            }
            sequence = sequence.with_song(song)?;
        }
        let mut frames = 0;
        if let Some(repeats) = export_repeats {
            if repeats == 0 {
                return Err("export requires at least one pass".into());
            }
            sequence = sequence.with_clock(ClockSource::Internal)?;
            let pass = manifest
                .song
                .as_ref()
                .map_or(manifest.pattern_steps[0] as u64, |song| {
                    song.sections
                        .iter()
                        .map(|s| manifest.pattern_steps[s.pattern] as u64 * u64::from(s.repeats))
                        .sum()
                });
            let steps = pass * u64::from(repeats);
            let interval =
                f64::from(rate) * 60.0 / (manifest.bpm * f64::from(manifest.steps_per_beat));
            frames =
                (interval * (steps as f64 + (steps % 2) as f64 * manifest.swing)).round() as u64;
            if frames > u64::from(u32::MAX - 128) / 8 {
                return Err("export exceeds the WAV file size limit".into());
            }
        }
        let mut clock =
            Sequencer::new(Arc::new(sequence), rate).ok_or("invalid groovebox sample rate")?;
        if export_repeats.is_some() {
            clock.set_running(true);
        }
        let base = path.parent().unwrap_or(Path::new("."));
        let mut tracks = Vec::new();
        let mut routes = Vec::new();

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
            let mut route = Route::new(
                address,
                rate,
                patch,
                SoundOptions {
                    compressor: spec.compressor.or_else(|| {
                        spec.compressor_db.map(|threshold_db| CompressorSettings {
                            threshold_db,
                            ..CompressorSettings::default()
                        })
                    }),
                    instrument,
                    sampler_bank: bank.as_ref(),
                    ..SoundOptions::default()
                },
            )?;
            if route.instrument.is_none() {
                route
                    .synth
                    .prepare_mpe_lower(STEP_NOTES as u8, STEP_NOTES as u8);
            }
            routes.push(route);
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
                if !data.is_empty()
                    || saved.notes.len() > STEP_NOTES
                    || (saved.notes.is_empty() && saved.pedal.is_empty())
                {
                    return Err("duplicate recorded step or invalid recorded step size".into());
                }
                data.pedal = saved.pedal;
                for &note in &saved.notes {
                    if note.note > 127
                        || !(1..=128).contains(&note.gate_steps)
                        || note.member > 15
                        || (if note.member == 0 {
                            !note.expression.is_empty()
                        } else {
                            !note.expression.valid_for(note.gate_ticks())
                        })
                        || data.notes[..data.len]
                            .iter()
                            .any(|old| old.same_onset(note.member, note.note, note.onset_fraction))
                    {
                        return Err("invalid or duplicate recorded MIDI note".into());
                    }
                    data.insert(note);
                }
            }
            tracks.push(Track {
                pedal_steps: recorded
                    .iter()
                    .map(|steps| {
                        steps.iter().enumerate().fold(0, |mask, (s, data)| {
                            if data.pedal.is_empty() {
                                mask
                            } else {
                                mask | (1u128 << s)
                            }
                        })
                    })
                    .collect(),
                pending_pedal: PedalLane::default(),
                pedal_position: None,
                pedal_down: false,
                take: Take {
                    armed_id: 0,
                    id: 0,
                    conflict: false,
                    touched: vec![0; recorded.len()],
                },
                capacity_rejections: 0,
                pending: VecDeque::with_capacity(recorded.len()),
                recorded: recorded
                    .into_iter()
                    .map(|steps| RecordedPattern {
                        versions: [vec![RecordedStep::default(); steps.len()], steps],
                        selected: u128::MAX,
                        dirty: 0,
                        alternate_pedal: 0,
                    })
                    .collect(),
                patterns: spec.patterns.clone(),
                gates: [Gate::default(); 128],
                fractional_gates: 0,
                scheduled: Vec::with_capacity(STEP_NOTES),
                loop_voices: [None; STEP_NOTES],
                next_fraction: None,
                voice_order: 0,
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
        let recorder = Recorder::new(manifest.recording_timing);
        let saver = save::start(save_path, bytes, manifest)?;
        Ok((
            Self {
                take_serial: 0,
                input_pedal: false,
                waiting_pedal: None,
                last_take: None,
                take_button: [false; 2],
                clock,
                group,
                tracks,
                recorder,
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
                block_start: 0,
                block_end: 0,
                step_tick: 0,
                window: None,
            },
            routes,
            frames,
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

    pub fn begin_block(&mut self, frames: usize) {
        self.block_start = self.block_end;
        self.block_end += frames as u64;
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
            MOVE_CC | UNDO_CC | REDO_CC | UNDO_TAKE_CC | REDO_TAKE_CC
                | TRACK_GAIN_CC | TRACK_PAN_CC
                | SCENE_SLOT_CC | SCENE_STORE_CC | SCENE_RECALL_CC | SCENE_QUEUE_CC
                | EDIT_SECTION_CC | SECTION_SCENE_CC | SECTION_JUMP_CC | CANCEL_SECTION_JUMP_CC
                | 76..=79 | 82..=84
                | SAVE_CC | EDIT_PATTERN_CC | ERASE_CC | TRACK_MUTE_CC | TRACK_SOLO_CC
                | COPY_TRACK_CC | COPY_PATTERN_CC | COPY_CC
        )
        .then_some((number, value))
    }

    pub fn needs_control_boundary(&self, message: Message) -> bool {
        self.recorder.armed
            && self.clock.is_running()
            && matches!(
                message,
                Message::MpeMember {
                    event: MemberEvent::Bend(_)
                        | MemberEvent::Pressure(_)
                        | MemberEvent::Timbre(_)
                        | MemberEvent::AllNotesOff
                        | MemberEvent::AllSoundOff
                        | MemberEvent::ResetControllers
                        | MemberEvent::RegisteredControl { number: 6, .. },
                    ..
                } | Message::ControlChange {
                    number: 120 | 121 | 123,
                    ..
                } | Message::Midi2ControlChange {
                    number: 120 | 121 | 123,
                    ..
                }
            )
    }

    pub fn recording_input(&self, message: Message) -> Option<(u8, KeyEvent)> {
        if !self.recorder.armed || !self.clock.is_running() {
            return None;
        }
        match message {
            Message::MpeMember {
                event: MemberEvent::NoteOff(note) | MemberEvent::NoteOn { note, velocity: 0 },
                ..
            }
            | Message::NoteOn { note, velocity: 0 }
            | Message::NoteOff(note)
            | Message::Midi1NoteOff { note, .. }
            | Message::Midi2NoteOff { note, .. } => Some((note, KeyEvent::Off)),
            Message::MpeMember {
                event: MemberEvent::NoteOn { note, velocity },
                ..
            }
            | Message::NoteOn { note, velocity }
                if velocity <= 127 =>
            {
                Some((note, KeyEvent::On(velocity_16(velocity))))
            }
            Message::Midi2NoteOn { note, velocity } => Some((note, KeyEvent::On(velocity))),
            _ => None,
        }
    }

    fn recording_tick(&self) -> u64 {
        let frame = self.block_start + self.cursor as u64;
        let fraction = self.window.map_or(0, |window| {
            // next_step excludes the event frame. A key exactly at the next
            // internal boundary can arrive before that boundary is emitted.
            if !self.clock.uses_midi_clock() && frame >= window.start_frame + window.frames {
                TICKS
            } else {
                window.fraction(frame)
            }
        });
        self.step_tick + u64::from(fraction)
    }

    /// Read the actual synth state after the controller was applied, including RPN ranges.
    pub fn capture_expression(&mut self, source: &PolySynth, channel: Option<u8>) {
        if !self.recorder.armed || !self.clock.is_running() {
            return;
        }
        let Some(zone) = source.mpe_zone() else {
            return;
        };
        let tick = self.recording_tick();
        let end = source.mpe_members();
        let members = channel.map_or(1..=end, |ch| {
            let member = zone.member_number(ch);
            member..=member
        });
        let track = &mut self.tracks[self.recorder.selected];
        for member in members {
            if self.recorder.active[usize::from(member)] != 0
                && let Some(state) = source.member_expression(member)
            {
                self.recorder.expression(track, member, state, tick);
            }
        }
    }

    pub fn record_from(
        &mut self,
        source: &PolySynth,
        message: Message,
        note: u8,
        key_event: KeyEvent,
    ) {
        let channel = match message {
            Message::MpeMember { channel, .. } => source
                .mpe_zone()
                .expect("MPE recording route")
                .member_number(channel),
            _ => 0,
        };
        let tick = self.recording_tick();
        // Before the first clock or exactly at an un-emitted internal boundary,
        // let step() choose the actual destination after a song/pattern change.
        let onset = if self.recorder.timing == RecordingTiming::AsPlayed
            && self.window.is_some()
            && tick - self.step_tick < u64::from(TICKS)
        {
            self.clock.last_step().map(|(pattern, step)| Onset {
                pattern,
                step,
                fraction: (tick - self.step_tick) as u8,
            })
        } else {
            None
        };
        self.recorder.input(
            &mut self.tracks[self.recorder.selected],
            channel,
            note,
            key_event,
            source.member_expression(channel).unwrap_or_default(),
            tick,
            onset,
        );
    }

    pub fn record_pedal(&mut self, down: bool) {
        let previous = std::mem::replace(&mut self.input_pedal, down);
        if self.recorder.armed && previous != down {
            if self.clock.is_running() {
                self.capture_pedal(previous, down);
            } else {
                self.waiting_pedal = down.then_some(true);
            }
        }
    }

    fn capture_pedal(&mut self, previous: bool, down: bool) {
        let offset = self.recording_tick() - self.step_tick;
        if self.window.is_some()
            && offset < u64::from(TICKS)
            && let Some((p, s)) = self.clock.last_step()
        {
            let track = &mut self.tracks[self.recorder.selected];
            if track.pedal_steps[p] == 0 && (s != 0 || offset != 0) {
                track.edit_capture(p, 0, |data| data.pedal.set(0, previous));
            }
            track.edit_capture(p, s, |data| data.pedal.set(offset as u8, down));
            self.waiting_pedal = None;
        } else {
            self.waiting_pedal = Some(down);
        }
    }

    pub fn resize_mpe_recording(&mut self, old: u8, active: u8) {
        let tick = self.recording_tick();
        self.recorder
            .release_members(&mut self.tracks[self.recorder.selected], tick, |member| {
                (member > active && member <= old) || (member == 0 && (old == 0 || active == 0))
            });
    }

    pub fn release_recording_input(&mut self, zone: Option<MpeZone>, message: Message) {
        let tick = self.recording_tick();
        match message {
            Message::MpeMember {
                channel,
                event: MemberEvent::AllNotesOff | MemberEvent::AllSoundOff,
            } => {
                if let Some(zone) = zone {
                    self.recorder.release_members(
                        &mut self.tracks[self.recorder.selected],
                        tick,
                        |member| member == zone.member_number(channel),
                    );
                }
            }
            Message::ControlChange {
                number: 120 | 123, ..
            }
            | Message::Midi2ControlChange {
                number: 120 | 123, ..
            } => {
                self.recorder.release_members(
                    &mut self.tracks[self.recorder.selected],
                    tick,
                    |_| true,
                );
            }
            _ => {}
        }
    }

    fn reset_edit_controls(&mut self) {
        self.take_button.fill(false);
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
        self.waiting_pedal = None;
        let tick = self.recording_tick();
        self.recorder.finish(&mut self.tracks, tick);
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
        if destination.iter().any(|step| !step.is_empty()) {
            return Err(TransferError::DestinationOccupied);
        }
        let Some(last) = self.tracks[track].recorded[pattern]
            .iter()
            .rposition(|step| !step.is_empty())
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

    fn swap_take(
        &mut self,
        redo: bool,
        routes: &mut [Route],
        mut render: impl FnMut(&mut Route),
    ) -> save::HistoryResult {
        use save::HistoryResult;
        let Some((id, undone)) = self.last_take else {
            return HistoryResult::Empty;
        };
        if self.recorder.armed || redo != undone {
            return HistoryResult::Empty;
        }
        if self
            .tracks
            .iter()
            .any(|track| track.take.id == id && track.take.conflict)
        {
            return HistoryResult::Changed;
        }
        for (track, route) in self
            .tracks
            .iter_mut()
            .zip(routes)
            .filter(|(track, _)| track.take.id == id)
        {
            for pattern in 0..track.take.touched.len() {
                let keys = track.take.touched[pattern];
                if keys == 0 {
                    continue;
                }
                track.release_recorded_pattern(route, pattern, &mut render);
                let recorded = &mut track.recorded[pattern];
                recorded.selected ^= keys;
                let changed_pedal = (recorded.alternate_pedal ^ track.pedal_steps[pattern]) & keys;
                recorded.alternate_pedal ^= changed_pedal;
                track.pedal_steps[pattern] ^= changed_pedal;
                track.mark_dirty(pattern, keys);
            }
        }
        self.last_take = Some((id, !undone));
        HistoryResult::Applied
    }

    pub fn recording_capacity_rejections(&self, track: usize) -> Option<u64> {
        self.tracks
            .get(track)
            .map(|track| track.capacity_rejections)
    }

    pub fn save_status(&self) -> crate::monitor::SongSaveStatus {
        let pending_edits = self.mix_dirty != 0
            || self.assignments_dirty != 0
            || self.scenes.has_pending_changes()
            || self.tracks.iter().any(|track| !track.pending.is_empty());
        self.saver.status(self.save_requested, pending_edits)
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
                    if self.recorder.armed && self.input_pedal {
                        self.capture_pedal(true, true);
                    }
                }
            }
            84 => {
                if self.recorder.armed != value.is_on() {
                    if value.is_on() {
                        self.take_serial += 1;
                    } else {
                        self.finish_recording();
                        if self
                            .tracks
                            .iter()
                            .any(|track| track.take.id == self.take_serial)
                        {
                            self.last_take = Some((self.take_serial, false));
                        }
                    }
                    for track in &mut self.tracks {
                        track.take.armed_id = if value.is_on() { self.take_serial } else { 0 };
                    }
                    self.recorder.armed = value.is_on();
                    if self.recorder.armed && self.input_pedal {
                        self.capture_pedal(true, true);
                    }
                }
            }
            UNDO_TAKE_CC | REDO_TAKE_CC => {
                let redo = number == REDO_TAKE_CC;
                let held =
                    std::mem::replace(&mut self.take_button[usize::from(redo)], value.is_on());
                if value.is_on() && !held {
                    self.history_result =
                        Some((redo, self.swap_take(redo, routes, render_before_change)));
                }
            }
            SAVE_CC => {
                let pressed = value.is_on();
                if pressed && !self.save_held {
                    let tick = self.recording_tick();
                    self.recorder.checkpoint(&mut self.tracks, tick);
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
                if !self.saver.send_change(update) {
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
                if !self.saver.send_change(update) {
                    return;
                }
                self.assignments_dirty &= !(1u128 << index);
                budget -= 1;
            }
        }
        for (index, track) in self.tracks.iter_mut().enumerate() {
            while let Some(&pattern) = track.pending.front() {
                if budget == 0 {
                    return;
                }
                let recorded = &mut track.recorded[pattern];
                let step = recorded.dirty.trailing_zeros() as usize;
                let message = save::Update::Step {
                    track: index,
                    pattern,
                    step,
                    data: recorded[step],
                };
                if !self.saver.send_change(message) {
                    return;
                }
                recorded.dirty &= !(1 << step);
                if recorded.dirty == 0 {
                    track.pending.pop_front();
                }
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
        self.window = None;
        for (track, route) in self.tracks.iter_mut().zip(routes) {
            track.clear(route);
        }
    }

    pub fn stop_on_input_loss(&mut self, routes: &mut [Route]) {
        self.input_pedal = false;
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

    fn check_clock_timeout(
        &mut self,
        routes: &mut [Route],
        frame: usize,
        mono: &mut [f32],
        scratch: &mut [StereoFrame],
        mix: &mut [StereoFrame64],
    ) {
        if let Some(deadline) = self
            .clock
            .missing_clock_deadline(self.block_start + frame as u64)
        {
            let offset = deadline.saturating_sub(self.block_start) as usize;
            self.play_window(routes, offset, false, mono, scratch, mix);
            for route in routes.iter_mut() {
                route.render_to(offset, mono, scratch, mix);
            }
            self.cursor = offset;
            self.disconnected(routes);
        }
    }

    fn play_window(
        &mut self,
        routes: &mut [Route],
        until: usize,
        finish: bool,
        mono: &mut [f32],
        scratch: &mut [StereoFrame],
        mix: &mut [StereoFrame64],
    ) {
        if let Some(window) = self.window {
            for (track, route) in self.tracks.iter_mut().zip(routes) {
                if track.next_fraction.is_some() {
                    track.play_substeps(
                        route,
                        window,
                        self.block_start,
                        until,
                        finish,
                        mono,
                        scratch,
                        mix,
                    );
                }
            }
        }
    }

    pub fn advance(
        &mut self,
        all_routes: &mut [Route],
        frame: usize,
        mono: &mut [f32],
        scratch: &mut [StereoFrame],
        mix: &mut [StereoFrame64],
    ) {
        let (_, routes) = all_routes.split_at_mut(all_routes.len() - self.tracks.len());
        self.check_clock_timeout(routes, frame, mono, scratch, mix);
        while let Some((offset, _)) = self.clock.next_step(frame.saturating_sub(self.cursor)) {
            self.cursor += offset;
            self.play_window(routes, self.cursor, true, mono, scratch, mix);
            if self.window.is_some() {
                self.step_tick += u64::from(TICKS);
            }
            self.window = Some(Window {
                start_frame: self.block_start + self.cursor as u64,
                frames: self.clock.internal_step_frames() as u64,
                first: 0,
                end: TICKS,
            });
            self.emit(routes, self.cursor, mono, scratch, mix);
        }
        self.play_window(routes, frame, false, mono, scratch, mix);
        self.cursor = self.cursor.max(frame);
    }

    pub fn transport(
        &mut self,
        all_routes: &mut [Route],
        message: Transport,
        frame: usize,
        mono: &mut [f32],
        scratch: &mut [StereoFrame],
        mix: &mut [StereoFrame64],
    ) {
        if !self.clock.uses_midi_clock() {
            return;
        }
        let (_, routes) = all_routes.split_at_mut(all_routes.len() - self.tracks.len());
        self.check_clock_timeout(routes, frame, mono, scratch, mix);
        let pulse = message == Transport::Clock && self.clock.is_running();
        self.play_window(routes, frame, pulse, mono, scratch, mix);
        self.cursor = frame;
        let now = self.block_start + frame as u64;
        let step = self.clock.transport_at(message, now).is_some();
        if pulse {
            if step && self.window.is_some() {
                self.step_tick += u64::from(TICKS);
            }
            self.window = self.clock.midi_step_pulse().map(|(index, count)| Window {
                start_frame: now,
                frames: self.clock.observed_pulse_frames(),
                first: index * TICKS / count,
                end: (index + 1) * TICKS / count,
            });
        }
        if step {
            self.emit(routes, frame, mono, scratch, mix);
        } else if matches!(
            message,
            Transport::Start | Transport::Stop | Transport::SongPosition(_)
        ) {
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
        if position.is_none() {
            self.window = None;
        }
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
            track.refresh_fraction();
        }
        // Record after playback so a fresh note is only heard from the live
        // instrument on this pass. The next visit to the step plays the loop.
        if self.recorder.armed {
            if let Some((pattern, step)) = position {
                if let Some(down) = self.waiting_pedal.take() {
                    self.tracks[self.recorder.selected]
                        .edit_capture(pattern, step, |data| data.pedal.set(0, down));
                }
                self.recorder.step(
                    &mut self.tracks[self.recorder.selected],
                    pattern,
                    step,
                    self.step_tick,
                );
            } else {
                self.finish_recording();
            }
        }
    }
}
