//! Sample-position step sequencer independent of audio and MIDI hardware.

use crate::midi::Transport;
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{self, Read},
    path::Path,
    sync::Arc,
};

const MIN_BPM: f64 = 30.0;
const MAX_BPM: f64 = 300.0;
const MAX_SWING: f64 = 0.75;
const PULSES_PER_BEAT: u8 = 24;
const MAX_SECTIONS: usize = u128::BITS as usize;

#[derive(Clone, Copy, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ClockSource {
    #[default]
    Internal,
    Midi,
}

struct MidiClock {
    pulse: u64,
    step_index: u64,
    next_step: u64,
    last_onset: Option<u64>,
    pulses_per_step: u64,
}

impl MidiClock {
    fn onset(&self, step: u64, swing: f64) -> u64 {
        let delay = (self.pulses_per_step as f64 * swing).round() as u64;
        step * self.pulses_per_step
            + if step % 2 == 1 {
                delay.min(self.pulses_per_step - 1)
            } else {
                0
            }
    }

    fn seek(&mut self, pulse: u64, swing: f64) {
        let step = pulse / self.pulses_per_step;
        self.last_onset = None;
        self.pulse = pulse;
        self.step_index = step + u64::from(self.onset(step, swing) < pulse);
        self.next_step = self.onset(self.step_index, swing);
    }
}

#[derive(Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hit {
    pub note: u8,
    /// MIDI velocity in the range 1–127.
    pub velocity: u8,
}

/// Steps in playback order. An empty step is a rest.
pub type Pattern = Vec<Vec<Hit>>;

/// One pattern occurrence, with a bounded number of consecutive repeats.
#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Section {
    pub pattern: usize,
    #[serde(default = "one_repeat")]
    pub repeats: u8,
    /// Groovebox mixer slot recalled when playback enters this section.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mix_scene: Option<u8>,
}

fn one_repeat() -> u8 {
    1
}

fn loop_song() -> bool {
    true
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Song {
    pub sections: Vec<Section>,
    #[serde(default = "loop_song", rename = "loop")]
    pub looping: bool,
}

#[derive(Clone, Copy)]
enum Selection {
    Pattern(usize),
    Song,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PlaybackState {
    Stopped,
    Running,
    Ended,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PositionKind {
    Cued,
    Played,
}

#[derive(Clone, Copy, Serialize)]
pub struct SectionPosition {
    pub index: usize,
    /// The first pass is 1.
    pub pass: u8,
    pub passes: u8,
    pub assigned_scene: Option<u8>,
}

#[derive(Clone, Copy, Serialize)]
pub struct PlaybackPosition {
    pub kind: PositionKind,
    pub pattern: usize,
    pub step: usize,
    pub step_count: usize,
    pub section: Option<SectionPosition>,
}

#[derive(Clone, Copy, Serialize)]
pub struct PlaybackStatus {
    pub clock: ClockSource,
    pub state: PlaybackState,
    pub position: Option<PlaybackPosition>,
    pub queued_section: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sequence {
    bpm: f64,
    #[serde(default)]
    swing: f64,
    steps_per_beat: u8,
    #[serde(default)]
    clock: ClockSource,
    patterns: Vec<Pattern>,
    #[serde(default)]
    song: Option<Song>,
}

impl Sequence {
    pub fn new(
        bpm: f64,
        swing: f64,
        steps_per_beat: u8,
        patterns: Vec<Pattern>,
    ) -> io::Result<Self> {
        let sequence = Self {
            bpm,
            swing,
            steps_per_beat,
            clock: ClockSource::Internal,
            patterns,
            song: None,
        };
        sequence.validate()?;
        Ok(sequence)
    }

    pub fn load(path: impl AsRef<Path>) -> io::Result<Self> {
        const MAX_BYTES: u64 = 1024 * 1024;
        let mut bytes = Vec::new();
        File::open(path)?
            .take(MAX_BYTES + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(io::Error::other("rhythm sequence exceeds 1 MiB"));
        }
        let sequence: Self = serde_json::from_slice(&bytes)?;
        sequence.validate()?;
        Ok(sequence)
    }

    pub fn with_clock(mut self, source: ClockSource) -> io::Result<Self> {
        self.clock = source;
        self.validate()?;
        Ok(self)
    }

    pub fn with_song(mut self, song: Song) -> io::Result<Self> {
        self.song = Some(song);
        self.validate()?;
        Ok(self)
    }

    pub fn uses_mix_scenes(&self) -> bool {
        self.song.as_ref().is_some_and(|song| {
            song.sections
                .iter()
                .any(|section| section.mix_scene.is_some())
        })
    }

    fn validate(&self) -> io::Result<()> {
        let sizes_valid = (1..=128).contains(&self.patterns.len())
            && self
                .patterns
                .iter()
                .all(|pattern| (1..=128).contains(&pattern.len()));
        let hits_valid = sizes_valid
            && self.patterns.iter().flatten().all(|step| {
                step.len() <= 8
                    && step
                        .iter()
                        .all(|hit| hit.note <= 127 && (1..=127).contains(&hit.velocity))
            });
        if !(MIN_BPM..=MAX_BPM).contains(&self.bpm)
            || !(0.0..=MAX_SWING).contains(&self.swing)
            || !(1..=16).contains(&self.steps_per_beat)
            || !hits_valid
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid rhythm tempo, swing, subdivision, pattern or hit",
            ));
        }
        if matches!(self.clock, ClockSource::Midi) && PULSES_PER_BEAT % self.steps_per_beat != 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "MIDI Clock requires steps_per_beat to divide 24",
            ));
        }
        if self.song.as_ref().is_some_and(|song| {
            !(1..=MAX_SECTIONS).contains(&song.sections.len())
                || song.sections.iter().any(|section| {
                    section.pattern >= self.patterns.len() || !(1..=128).contains(&section.repeats)
                })
        }) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid song section, pattern index or repeat count",
            ));
        }
        Ok(())
    }
}

struct IndexedSection {
    end_step: u64,
    mix_scene: Option<u8>,
}

/// An independent transport over an immutable sequence shared across routes.
pub struct Sequencer {
    sequence: Arc<Sequence>,
    rate: f64,
    bpm: f64,
    swing: f64,
    interval: f64,
    until_step: f64,
    pattern: usize,
    active: Selection,
    pending: Option<Selection>,
    queued_section: Option<usize>,
    position_kind: Option<PositionKind>,
    section: usize,
    section_index: Vec<IndexedSection>,
    assigned_sections: u128,
    /// A seek resolves its cue at the first emitted step, after any intervening live edits.
    pending_seek_wrapped: Option<bool>,
    emitted_scene: Option<u8>,
    repetition: u8,
    ended: bool,
    step: usize,
    long: bool,
    running: bool,
    midi: Option<MidiClock>,
    last_clock_frame: Option<u64>,
    pulse_frames: f64,
}

impl Sequencer {
    pub fn new(sequence: Arc<Sequence>, rate: u32) -> Option<Self> {
        if !(44_100..=384_000).contains(&rate) {
            return None;
        }
        sequence.validate().ok()?;
        let midi = matches!(sequence.clock, ClockSource::Midi).then(|| MidiClock {
            pulse: 0,
            step_index: 0,
            next_step: 0,
            last_onset: None,
            pulses_per_step: u64::from(PULSES_PER_BEAT / sequence.steps_per_beat),
        });
        let selected = if sequence.song.is_some() {
            Selection::Song
        } else {
            Selection::Pattern(0)
        };
        let mut section_index = Vec::new();
        let mut assigned_sections = 0;
        if let Some(song) = &sequence.song {
            section_index.reserve_exact(song.sections.len());
            let mut end_step = 0;
            for (index, section) in song.sections.iter().enumerate() {
                end_step +=
                    sequence.patterns[section.pattern].len() as u64 * u64::from(section.repeats);
                if section.mix_scene.is_some() {
                    assigned_sections |= 1u128 << index;
                }
                section_index.push(IndexedSection {
                    end_step,
                    mix_scene: section.mix_scene,
                });
            }
        }
        let mut clock = Self {
            bpm: sequence.bpm,
            swing: sequence.swing,
            sequence,
            rate: f64::from(rate),
            interval: 0.0,
            until_step: 0.0,
            pattern: 0,
            active: selected,
            pending: Some(selected),
            queued_section: None,
            position_kind: None,
            section: 0,
            section_index,
            assigned_sections,
            pending_seek_wrapped: None,
            emitted_scene: None,
            repetition: 0,
            ended: false,
            step: 0,
            long: true,
            running: false,
            midi,
            last_clock_frame: None,
            pulse_frames: 0.0,
        };
        clock.update_interval();
        Some(clock)
    }

    fn update_interval(&mut self) {
        self.interval = self.rate * 60.0 / (self.bpm * f64::from(self.sequence.steps_per_beat));
    }

    pub fn set_bpm(&mut self, bpm: f64) {
        if (MIN_BPM..=MAX_BPM).contains(&bpm) {
            self.bpm = bpm;
            self.update_interval();
        }
    }

    pub fn set_swing(&mut self, swing: f64) {
        if (0.0..=MAX_SWING).contains(&swing) {
            self.swing = swing;
        }
    }

    pub fn select_pattern(&mut self, pattern: usize) {
        if pattern < self.sequence.patterns.len() {
            self.cancel_section_jump();
            self.pending = Some(Selection::Pattern(pattern));
        }
    }

    /// Queues the arrangement from its first section at the next pattern boundary.
    pub fn select_song(&mut self) {
        if self.sequence.song.is_some() {
            self.cancel_section_jump();
            self.pending = Some(Selection::Song);
        }
    }

    /// Launch a song section at the next pattern boundary on the running transport.
    pub fn queue_section(&mut self, index: usize) {
        if self.running && index < self.section_count() {
            self.queued_section = Some(index);
        }
    }

    pub fn cancel_section_jump(&mut self) {
        self.queued_section = None;
    }

    pub fn section_count(&self) -> usize {
        self.section_index.len()
    }

    pub fn section_scene(&self, index: usize) -> Option<u8> {
        self.section_index.get(index)?.mix_scene
    }

    /// Changes a future cue for this transport. Returns true only for a changed assignment.
    pub fn set_section_scene(&mut self, index: usize, scene: Option<u8>) -> bool {
        let Some(section) = self.section_index.get_mut(index) else {
            return false;
        };
        if section.mix_scene == scene {
            return false;
        }
        section.mix_scene = scene;
        let bit = 1u128 << index;
        if scene.is_some() {
            self.assigned_sections |= bit;
        } else {
            self.assigned_sections &= !bit;
        }
        true
    }

    fn scene_at_seek(&self, wrapped: bool) -> Option<u8> {
        // The highest assigned bit up to this section supplies the inherited cue.
        let through_section = u128::MAX >> (MAX_SECTIONS - 1 - self.section);
        let mut candidates = self.assigned_sections & through_section;
        if candidates == 0 && wrapped {
            candidates = self.assigned_sections;
        }
        let index = candidates.checked_ilog2()? as usize;
        self.section_index[index].mix_scene
    }

    fn seek(&mut self, position: u64) {
        self.cancel_section_jump();
        if let Some(selection) = self.pending.take() {
            self.active = selection;
        }
        self.position_kind = Some(PositionKind::Cued);
        self.ended = false;
        self.section = 0;
        self.repetition = 0;
        self.step = 0;
        self.pending_seek_wrapped = None;
        self.emitted_scene = None;
        match self.active {
            Selection::Pattern(pattern) => {
                self.pattern = pattern;
                self.step = (position % self.sequence.patterns[pattern].len() as u64) as usize;
            }
            Selection::Song => {
                let song = self.sequence.song.as_ref().expect("validated song");
                let last = self.section_index.last().expect("validated song");
                let wrapped = position >= last.end_step;
                if wrapped && !song.looping {
                    self.position_kind = None;
                    self.ended = true;
                    self.running = false;
                    return;
                }
                let position = position % last.end_step;
                self.section = self
                    .section_index
                    .partition_point(|entry| entry.end_step <= position);
                self.pattern = song.sections[self.section].pattern;
                let steps = self.sequence.patterns[self.pattern].len() as u64;
                let start = self
                    .section
                    .checked_sub(1)
                    .map_or(0, |i| self.section_index[i].end_step);
                self.repetition = ((position - start) / steps) as u8;
                self.step = ((position - start) % steps) as usize;
                self.pending_seek_wrapped = Some(wrapped);
            }
        }
    }

    /// Starting a stopped transport begins at the first step.
    pub fn set_running(&mut self, running: bool) {
        if self.uses_midi_clock() || self.running == running {
            return;
        }
        self.running = running;
        if running {
            self.until_step = 0.0;
            self.seek(0);
            self.long = true;
        } else {
            self.cancel_section_jump();
        }
    }

    pub fn is_running(&self) -> bool {
        self.running
    }

    pub fn uses_midi_clock(&self) -> bool {
        self.midi.is_some()
    }

    /// Stops an external transport after input loss while preserving its position.
    pub fn midi_disconnected(&mut self) {
        self.last_clock_frame = None;
        self.cancel_section_jump();
        if self.uses_midi_clock() {
            self.running = false;
        }
    }

    /// Returns the precise release frame for a silent external transport.
    pub fn missing_clock_deadline(&self, now: u64) -> Option<u64> {
        let last = self.last_clock_frame?;
        let grace = ((self.pulse_frames * 12.0).ceil() as u64).max(self.rate as u64 / 4);
        let deadline = last.saturating_add(grace);
        (self.running && now >= deadline).then_some(deadline)
    }

    /// Frame-aware transport for live MIDI. Frame numbers are monotonic per clock.
    pub fn transport_at(&mut self, message: Transport, now: u64) -> Option<&[Hit]> {
        if !self.uses_midi_clock() {
            return None;
        }
        if self.missing_clock_deadline(now).is_some() {
            self.midi_disconnected();
        }
        match message {
            Transport::Clock if self.running => {
                if let Some(last) = self.last_clock_frame.replace(now) {
                    let delta = now.saturating_sub(last) as f64;
                    if delta > 0.0 && delta < self.nominal_pulse_frames() * 16.0 {
                        self.pulse_frames += (delta - self.pulse_frames) * 0.5;
                    }
                }
            }
            Transport::Start | Transport::Continue | Transport::SongPosition(_) => {
                self.last_clock_frame = Some(now);
                self.pulse_frames = self.nominal_pulse_frames();
            }
            Transport::Stop => self.last_clock_frame = None,
            _ => {}
        }
        self.transport(message)
    }

    pub fn observed_pulse_frames(&self) -> u64 {
        self.pulse_frames.round().max(1.0) as u64
    }

    /// Applies transport in wire order. The first clock after Start triggers
    /// step zero. Hits returned by Clock belong at that MIDI event's frame.
    pub fn transport(&mut self, message: Transport) -> Option<&[Hit]> {
        let midi = self.midi.as_mut()?;
        match message {
            Transport::Start => {
                midi.seek(0, self.swing);
                self.seek(0);
                self.running = true;
            }
            Transport::Continue => self.running = !self.ended,
            Transport::Stop => {
                self.running = false;
                self.cancel_section_jump();
            }
            Transport::SongPosition(position) if position <= 0x3fff => {
                midi.seek(u64::from(position) * 6, self.swing);
                let step_index = midi.step_index;
                self.seek(step_index);
            }
            Transport::Clock if self.running => {
                let pulse = midi.pulse;
                midi.pulse += 1;
                if pulse == midi.next_step {
                    midi.last_onset = Some(pulse);
                    midi.step_index += 1;
                    midi.next_step = midi.onset(midi.step_index, self.swing);
                    return Some(self.advance_step().unwrap_or(&[]));
                }
            }
            _ => {}
        }
        None
    }

    /// Advances through at most `frames` output frames. If a step occurs,
    /// returns its offset and hits. The caller must advance again using the
    /// remaining frame count, including the frame that contains the hit.
    pub fn next_step(&mut self, frames: usize) -> Option<(usize, &[Hit])> {
        if !self.running || self.uses_midi_clock() || frames == 0 {
            return None;
        }
        let offset = self.until_step.round() as usize;
        if offset >= frames {
            self.until_step -= frames as f64;
            return None;
        }
        // Keep the fractional frame so rounding cannot accumulate drift.
        let swing = if self.long { self.swing } else { -self.swing };
        self.until_step = self.until_step - offset as f64 + self.interval * (1.0 + swing);
        self.long = !self.long;
        Some((offset, self.advance_step().unwrap_or(&[])))
    }

    /// Length in frames of the just-emitted internal step, including swing and rounding.
    pub fn internal_step_frames(&self) -> usize {
        self.until_step.round().max(1.0) as usize
    }

    pub fn nominal_pulse_frames(&self) -> f64 {
        self.rate * 60.0 / (self.bpm * f64::from(PULSES_PER_BEAT))
    }

    /// Index of the most recently received MIDI pulse and pulse count in its swung step.
    pub fn midi_step_pulse(&self) -> Option<(u16, u16)> {
        let midi = self.midi.as_ref()?;
        let onset = midi.last_onset?;
        Some((
            (midi.pulse - 1 - onset) as u16,
            (midi.next_step - onset) as u16,
        ))
    }

    /// The pattern and step emitted by the last clock advance.
    pub fn last_step(&self) -> Option<(usize, usize)> {
        match self.position_kind {
            Some(PositionKind::Played) => Some((self.pattern, self.step - 1)),
            _ => None,
        }
    }

    /// Captures the transport at the last emitted step or the first step due after a seek.
    pub fn playback_status(&self) -> PlaybackStatus {
        let state = if self.ended {
            PlaybackState::Ended
        } else if self.running {
            PlaybackState::Running
        } else {
            PlaybackState::Stopped
        };
        let position = self.position_kind.map(|kind| {
            let section = match self.active {
                Selection::Pattern(_) => None,
                Selection::Song => {
                    let song = self.sequence.song.as_ref().expect("validated song");
                    Some(SectionPosition {
                        index: self.section,
                        pass: self.repetition + 1,
                        passes: song.sections[self.section].repeats,
                        assigned_scene: self.section_scene(self.section),
                    })
                }
            };
            PlaybackPosition {
                kind,
                pattern: self.pattern,
                step: match kind {
                    PositionKind::Cued => self.step,
                    PositionKind::Played => self.step - 1,
                },
                step_count: self.sequence.patterns[self.pattern].len(),
                section,
            }
        });
        PlaybackStatus {
            clock: self.sequence.clock,
            state,
            position,
            queued_section: self.queued_section,
        }
    }

    /// Scene cue belonging to the last emitted step, including the first step after a seek.
    pub fn last_step_scene(&self) -> Option<u8> {
        self.emitted_scene
    }

    fn enter_section(&mut self, index: usize) {
        let song = self.sequence.song.as_ref().expect("validated song");
        self.active = Selection::Song;
        self.section = index;
        self.pattern = song.sections[index].pattern;
        self.repetition = 0;
        self.step = 0;
        self.pending_seek_wrapped = None;
        self.emitted_scene = self.section_scene(index);
    }

    fn advance_step(&mut self) -> Option<&[Hit]> {
        self.emitted_scene = None;
        if self.step == self.sequence.patterns[self.pattern].len()
            || (self.step == 0 && (self.pending.is_some() || self.queued_section.is_some()))
        {
            self.step = 0;
            if let Some(index) = self.queued_section.take() {
                self.pending = None;
                self.enter_section(index);
            } else if self.pending.is_some() {
                self.seek(0);
            } else if matches!(self.active, Selection::Song) {
                let song = self.sequence.song.as_ref().expect("validated song");
                self.repetition += 1;
                if self.repetition == song.sections[self.section].repeats {
                    let next = self.section + 1;
                    if next == song.sections.len() {
                        if !song.looping {
                            self.position_kind = None;
                            self.running = false;
                            self.ended = true;
                            return None;
                        }
                        self.enter_section(0);
                    } else {
                        self.enter_section(next);
                    }
                }
            }
        }
        if let Some(wrapped) = self.pending_seek_wrapped.take() {
            self.emitted_scene = self.scene_at_seek(wrapped);
        }
        let hits = &self.sequence.patterns[self.pattern][self.step];
        self.step += 1;
        self.position_kind = Some(PositionKind::Played);
        Some(hits)
    }
}
