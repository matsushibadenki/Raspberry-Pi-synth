mod modulation;
mod mpe;
use crate::instruments::analog::{
    DEFAULT_RESONANCE, Ladder, LadderFrame, LadderOutput, LadderOutputFade, saturate_voice,
};
use crate::ramp::Ramp;
pub use modulation::{AnalogModulation, ModulationEnvelope};
use mpe::{Member, VoiceExpression};
use serde::{Deserialize, Serialize};
use std::f32::consts::{PI, TAU};

pub const VOICE_COUNT: usize = 8;
const TABLE_SIZE: usize = 2048;
const SAW_TABLES: usize = 10;
const LIMIT: f32 = 0.95;
const KNEE: f32 = 0.8;
const HEADROOM: f32 = 0.25;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Waveform {
    Sine,
    Saw,
}

/// Output response of the analog synth's resonant ladder filter.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FilterMode {
    #[default]
    LowPass,
    HighPass,
    BandPass,
}

/// Output slope of the analog synth's resonant ladder filter.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub enum FilterSlope {
    #[serde(rename = "12_db")]
    Db12,
    #[default]
    #[serde(rename = "24_db")]
    Db24,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Parameters {
    pub waveform: Waveform,
    pub cutoff_hz: f64,
    #[serde(default)]
    pub filter_mode: FilterMode,
    #[serde(default)]
    pub filter_slope: FilterSlope,
    #[serde(default = "default_filter_resonance")]
    pub filter_resonance: f64,
    #[serde(default)]
    pub filter_drive_db: f64,
    #[serde(default)]
    pub modulation: AnalogModulation,
    pub attack_ms: f64,
    pub decay_ms: f64,
    pub sustain: f64,
    pub release_ms: f64,
    pub gain_db: f64,
}

const fn default_filter_resonance() -> f64 {
    DEFAULT_RESONANCE
}

impl Default for Parameters {
    fn default() -> Self {
        Self {
            waveform: Waveform::Sine,
            cutoff_hz: 18_000.0,
            filter_mode: FilterMode::default(),
            filter_slope: FilterSlope::default(),
            filter_resonance: DEFAULT_RESONANCE,
            filter_drive_db: 0.0,
            modulation: AnalogModulation::default(),
            attack_ms: 5.0,
            decay_ms: 100.0,
            sustain: 0.8,
            release_ms: 5.0,
            gain_db: 0.0,
        }
    }
}

impl Parameters {
    pub(crate) fn is_valid(self) -> bool {
        (20.0..=20_000.0).contains(&self.cutoff_hz)
            && (0.0..=1.0).contains(&self.filter_resonance)
            && (0.0..=24.0).contains(&self.filter_drive_db)
            && self.modulation.is_valid()
            && (0.0..=1.0).contains(&self.sustain)
            && (-60.0..=24.0).contains(&self.gain_db)
            && [self.attack_ms, self.decay_ms, self.release_ms]
                .iter()
                .all(|time| (0.0..=5_000.0).contains(time))
    }
}

#[derive(Clone, Copy, Default)]
struct NoteOrder {
    on: u64,
    off: u64,
}

#[derive(Clone, Copy)]
enum Envelope {
    Attack {
        frame: u32,
        total: u32,
    },
    Decay {
        frame: u32,
        total: u32,
    },
    Sustain,
    Release {
        frame: u32,
        total: u32,
        start: f64,
        order: u64,
    },
}

impl Envelope {
    fn next_level(&mut self, level: &mut f64, sustain: f64, decay_frames: u32) -> bool {
        match self {
            Self::Attack { frame, total } => {
                *frame += 1;
                *level = f64::from(*frame) / f64::from(*total);
                if frame == total {
                    *self = Self::Decay {
                        frame: 0,
                        total: decay_frames,
                    };
                }
            }
            Self::Decay { frame, total } => {
                *frame += 1;
                *level = 1.0 + (sustain - 1.0) * (f64::from(*frame) / f64::from(*total));
                if frame == total {
                    *self = Self::Sustain;
                }
            }
            Self::Sustain => *level = sustain,
            Self::Release {
                frame,
                total,
                start,
                ..
            } => {
                *frame += 1;
                if frame == total {
                    *level = 0.0;
                    return false;
                }
                *level = *start * (1.0 - f64::from(*frame) / f64::from(*total));
            }
        }
        true
    }
}

struct Voice {
    note: u8,
    note_id: u64,
    started: u64,
    phase: f64,
    step: f64,
    saw_table: usize,
    velocity: f64,
    pressure_gain: Ramp,
    expression: Option<VoiceExpression>,
    pedal_held: bool,
    envelope: Envelope,
    level: f64,
    mod_envelope: Option<Envelope>,
    mod_level: f64,
    filtered: f64,
    detuned_phase: f64,
    ladder: Option<Ladder>,
    last: f64,
}

impl Voice {
    fn release(&mut self, total: u32, mod_total: u32, order: u64) {
        self.envelope = Envelope::Release {
            frame: 0,
            total,
            start: self.level,
            order,
        };
        if let Some(envelope) = &mut self.mod_envelope {
            *envelope = Envelope::Release {
                frame: 0,
                total: mod_total,
                start: self.mod_level,
                order,
            };
        }
    }
}

struct VoiceSlot {
    voice: Option<Voice>,
    // A short continuation of the last sample removes the step when stealing.
    tail: Ramp,
}

fn make_saw_tables() -> Vec<f32> {
    let mut tables = vec![0.0; SAW_TABLES * TABLE_SIZE];
    for harmonic in 1_usize..=1 << (SAW_TABLES - 1) {
        let first_table = harmonic.next_power_of_two().trailing_zeros() as usize;
        let scale = 2.0 / (PI * harmonic as f32);
        for frame in 0..TABLE_SIZE {
            let sample = scale * (TAU * (harmonic * frame) as f32 / TABLE_SIZE as f32).sin();
            for table in first_table..SAW_TABLES {
                tables[table * TABLE_SIZE + frame] += sample;
            }
        }
    }
    tables
}

fn lookup(table: &[f32], phase: f64) -> f64 {
    let position = phase * TABLE_SIZE as f64;
    let index = position as usize;
    let first = f64::from(table[index % TABLE_SIZE]);
    let next = f64::from(table[(index + 1) % TABLE_SIZE]);
    first + (next - first) * (position - index as f64)
}

struct WaveTables {
    sine: [f32; TABLE_SIZE],
    saw: Vec<f32>,
}

impl WaveTables {
    fn oscillator(&self, phase: f64, saw_mix: f64, saw: impl FnOnce() -> f64) -> f64 {
        let sine = if saw_mix < 1.0 {
            (1.0 - saw_mix) * lookup(&self.sine, phase)
        } else {
            0.0
        };
        if saw_mix > 0.0 {
            sine + saw_mix * saw()
        } else {
            sine
        }
    }

    fn saw(&self, phase: f64, table: usize) -> f64 {
        let offset = table * TABLE_SIZE;
        lookup(&self.saw[offset..offset + TABLE_SIZE], phase)
    }

    fn saw_with_budget(&self, phase: f64, normal: usize, harmonics: f64, protection: f64) -> f64 {
        if protection == 0.0 || harmonics >= (2 << normal) as f64 {
            return self.saw(phase, normal);
        }
        let harmonics = harmonics.max(1.0);
        let upper = (harmonics as usize).ilog2().min(normal as u32) as usize;
        let lower = upper.saturating_sub(1);
        let start = self.saw(phase, lower);
        let limited = if lower == upper {
            start
        } else {
            let blend = harmonics / (1 << upper) as f64 - 1.0;
            start + blend * (self.saw(phase, upper) - start)
        };
        if protection >= 1.0 {
            limited
        } else {
            let unmodulated = self.saw(phase, normal);
            unmodulated + protection * (limited - unmodulated)
        }
    }
}

static WAVE_TABLES: std::sync::OnceLock<WaveTables> = std::sync::OnceLock::new();

/// An eight-voice engine for one MIDI input stream.
/// Rendering and event handling use fixed storage after construction.
pub struct PolySynth {
    sample_rate: f64,
    analog: bool,
    voices: [VoiceSlot; VOICE_COUNT],
    notes: [NoteOrder; 128],
    members: Box<[Member]>,
    mpe_zone: crate::midi::MpeZone,
    mpe_limit: u8,
    active_members: u8,
    manager_range: u8,
    member_range: u8,
    manager_wheel: f64,
    manager_rpn: mpe::Rpn,
    rejected_zones: u64,
    order: u64,
    tables: &'static WaveTables,
    parameters: Parameters,
    filter: Ramp,
    filter_output: LadderOutputFade,
    filter_resonance: Ramp,
    filter_drive: Ramp,
    modulation: Option<modulation::Controls>,
    gain: Ramp,
    sustain: Ramp,
    saw_mix: Ramp,
    pitch_ratio: Ramp,
    sustain_pedal: bool,
    channel_pressure: f64,
    attack_frames: u32,
    decay_frames: u32,
    release_frames: u32,
    smooth_frames: u32,
    fade_frames: u32,
}

impl PolySynth {
    /// Creates the engine and precomputes the band-limited oscillator tables.
    pub fn new(sample_rate: u32) -> Option<Self> {
        Self::with_analog(sample_rate, false)
    }

    /// Creates the dual-oscillator analog signal path.
    pub fn new_analog(sample_rate: u32) -> Option<Self> {
        if sample_rate < 25 {
            return None;
        }
        Self::with_analog(sample_rate, true)
    }

    fn with_analog(sample_rate: u32, analog: bool) -> Option<Self> {
        if sample_rate == 0 {
            return None;
        }
        let sample_rate = f64::from(sample_rate);
        let parameters = Parameters::default();
        Some(Self {
            sample_rate,
            analog,
            voices: std::array::from_fn(|_| VoiceSlot {
                voice: None,
                tail: Ramp::new(0.0),
            }),
            notes: [NoteOrder::default(); 128],
            members: Box::default(),
            mpe_zone: crate::midi::MpeZone::Lower,
            mpe_limit: 0,
            active_members: 0,
            manager_range: 2,
            member_range: 48,
            manager_wheel: 0.0,
            manager_rpn: mpe::Rpn::default(),
            rejected_zones: 0,
            order: 0,
            tables: WAVE_TABLES.get_or_init(|| WaveTables {
                sine: std::array::from_fn(|frame| (TAU * frame as f32 / TABLE_SIZE as f32).sin()),
                saw: make_saw_tables(),
            }),
            parameters,
            filter: Ramp::new(Self::filter_coefficient(
                sample_rate,
                parameters.cutoff_hz,
                analog,
            )),
            filter_output: LadderOutputFade::new(LadderOutput::new(
                parameters.filter_mode,
                parameters.filter_slope,
            )),
            filter_resonance: Ramp::new(parameters.filter_resonance),
            filter_drive: Ramp::new(1.0),
            modulation: analog.then(|| modulation::Controls::new(sample_rate)),
            gain: Ramp::new(1.0),
            sustain: Ramp::new(parameters.sustain),
            saw_mix: Ramp::new(0.0),
            pitch_ratio: Ramp::new(1.0),
            sustain_pedal: false,
            channel_pressure: 0.0,
            attack_frames: Self::frames(sample_rate, parameters.attack_ms),
            decay_frames: Self::frames(sample_rate, parameters.decay_ms),
            release_frames: Self::frames(sample_rate, parameters.release_ms),
            smooth_frames: Self::frames(sample_rate, 10.0),
            fade_frames: Self::frames(sample_rate, 5.0),
        })
    }

    pub(crate) fn uses_ladder(&self) -> bool {
        self.analog
    }

    /// Returns the current parameter targets. Continuous values may be ramping.
    pub fn parameters(&self) -> Parameters {
        self.parameters
    }

    /// Applies valid parameter targets. Filter, gain, sustain and waveform
    /// ramp over 10 ms. ADSR durations take effect when each stage begins.
    /// Returns false for out-of-range or non-finite parameters.
    pub fn set_parameters(&mut self, parameters: Parameters) -> bool {
        if !parameters.is_valid() {
            return false;
        }

        let previous = self.parameters;
        if parameters.cutoff_hz != previous.cutoff_hz {
            for expr in self
                .voices
                .iter_mut()
                .filter_map(|slot| slot.voice.as_mut()?.expression.as_mut())
            {
                expr.set_cutoff(
                    self.sample_rate,
                    parameters.cutoff_hz,
                    self.analog,
                    self.smooth_frames,
                );
            }
            self.filter.set(
                Self::filter_coefficient(self.sample_rate, parameters.cutoff_hz, self.analog),
                self.smooth_frames,
            );
        }
        if self.analog
            && (parameters.filter_mode != previous.filter_mode
                || parameters.filter_slope != previous.filter_slope)
        {
            self.filter_output.set(
                LadderOutput::new(parameters.filter_mode, parameters.filter_slope),
                self.smooth_frames,
            );
        }
        if self.analog && parameters.filter_resonance != previous.filter_resonance {
            self.filter_resonance
                .set(parameters.filter_resonance, self.smooth_frames);
        }
        if self.analog && parameters.filter_drive_db != previous.filter_drive_db {
            self.filter_drive.set(
                10.0_f64.powf(parameters.filter_drive_db / 20.0),
                self.smooth_frames,
            );
        }
        if parameters.modulation != previous.modulation
            && let Some(modulation) = &mut self.modulation
        {
            modulation.set(parameters.modulation, self.sample_rate, self.smooth_frames);
        }
        if parameters.gain_db != previous.gain_db {
            self.gain
                .set(10.0_f64.powf(parameters.gain_db / 20.0), self.smooth_frames);
        }
        if parameters.sustain != previous.sustain {
            self.sustain.set(parameters.sustain, self.smooth_frames);
        }
        if parameters.waveform != previous.waveform {
            self.saw_mix.set(
                if parameters.waveform == Waveform::Saw {
                    1.0
                } else {
                    0.0
                },
                self.smooth_frames,
            );
        }
        if parameters.attack_ms != previous.attack_ms {
            self.attack_frames = Self::frames(self.sample_rate, parameters.attack_ms);
        }
        if parameters.decay_ms != previous.decay_ms {
            self.decay_frames = Self::frames(self.sample_rate, parameters.decay_ms);
        }
        if parameters.release_ms != previous.release_ms {
            self.release_frames = Self::frames(self.sample_rate, parameters.release_ms);
        }
        self.parameters = parameters;
        true
    }

    /// Returns the number of occupied voices, including releasing voices.
    pub fn active_voice_count(&self) -> usize {
        self.voices
            .iter()
            .filter(|slot| slot.voice.is_some())
            .count()
    }

    /// Allocates a free voice, then prefers the oldest releasing voice,
    /// then the oldest held voice. Velocity zero is a Note Off.
    pub fn note_on(&mut self, note: u8, velocity: u8) {
        if note > 127 || velocity > 127 {
            return;
        }
        if velocity == 0 {
            self.note_off(note);
            return;
        }
        self.start_voice(note, f64::from(velocity) / 127.0, None);
    }

    /// Starts a MIDI 2.0 note with its original 16-bit velocity.
    /// A zero-velocity Note On remains a Note On.
    pub fn note_on_16(&mut self, note: u8, velocity: u16) {
        if note <= 127 {
            self.start_voice(note, f64::from(velocity) / f64::from(u16::MAX), None);
        }
    }

    fn start_voice(&mut self, note: u8, velocity: f64, member: Option<usize>) {
        let frequency = 440.0 * 2.0_f64.powf((f64::from(note) - 69.0) / 12.0);
        let step = frequency / self.sample_rate;
        if step >= 0.5 {
            return;
        }
        let member_bend = if let Some(index) = member {
            (f64::from(
                self.members[index]
                    .playback_range
                    .unwrap_or(self.member_range),
            ) / 12.0)
                .exp2()
        } else {
            1.0
        };
        let saw_table = Self::saw_table_at_step(step * self.max_global_ratio() * member_bend);
        let slot = self
            .voices
            .iter_mut()
            .min_by_key(|slot| match &slot.voice {
                None => (0, 0),
                Some(voice) => match voice.envelope {
                    Envelope::Release { order, .. } => (1, order),
                    _ => (2, voice.started),
                },
            })
            .unwrap();

        if let Some(stolen) = &slot.voice {
            slot.tail = Ramp::new(slot.tail.value + stolen.last);
            slot.tail.set(0.0, self.fade_frames);
        }
        let expression = member.map(|index| {
            VoiceExpression::new(
                index,
                &self.members[index],
                self.sample_rate,
                self.parameters.cutoff_hz,
                self.analog,
            )
        });
        let notes = match member {
            Some(index) => &mut self.members[index].notes,
            None => &mut self.notes,
        };
        let tracker = &mut notes[usize::from(note)];
        let note_id = tracker.on;
        tracker.on += 1;
        self.order += 1;
        slot.voice = Some(Voice {
            note,
            note_id,
            started: self.order,
            phase: 0.0,
            step,
            saw_table,
            velocity,
            pressure_gain: Ramp::new(1.0 + self.channel_pressure),
            expression,
            pedal_held: false,
            envelope: Envelope::Attack {
                frame: 0,
                total: self.attack_frames,
            },
            level: 0.0,
            mod_envelope: self.modulation.as_ref().map(|controls| Envelope::Attack {
                frame: 0,
                total: controls.attack_frames,
            }),
            mod_level: 0.0,
            filtered: 0.0,
            detuned_phase: 0.0,
            ladder: self.analog.then(|| Ladder::new(self.sample_rate)),
            last: 0.0,
        });
    }

    fn max_global_ratio(&self) -> f64 {
        let detune = if self.analog { 1.004_052 } else { 1.0 };
        let limit = (f64::from(self.manager_range) / 12.0).exp2();
        detune
            * limit
                .max(self.pitch_ratio.value)
                .max(self.pitch_ratio.target)
    }

    pub(crate) fn pressure(&mut self, note: Option<u8>, unit: f64) {
        if note.is_none() {
            self.channel_pressure = unit;
        }
        for voice in self
            .voices
            .iter_mut()
            .filter_map(|slot| slot.voice.as_mut())
        {
            if note.is_none_or(|key| key == voice.note) {
                voice.pressure_gain.set(1.0 + unit, self.smooth_frames);
            }
        }
    }

    fn saw_table_at_step(max_step: f64) -> usize {
        let harmonics = (0.499 / max_step)
            .floor()
            .clamp(1.0, (1 << (SAW_TABLES - 1)) as f64) as usize;
        harmonics.ilog2() as usize
    }

    fn update_saw_tables(&mut self) {
        let global = self.max_global_ratio();
        let member_limit = (f64::from(self.member_range) / 12.0).exp2();
        for voice in self
            .voices
            .iter_mut()
            .filter_map(|slot| slot.voice.as_mut())
        {
            // Include outstanding ramps and the frozen expression of released keys.
            let bend = voice.expression.as_ref().map_or(1.0, |expr| {
                let limit = self.members[expr.member]
                    .playback_range
                    .map_or(member_limit, |range| (f64::from(range) / 12.0).exp2());
                limit.max(expr.bend.value).max(expr.bend.target)
            });
            voice.saw_table = Self::saw_table_at_step(voice.step * global * bend);
        }
    }

    /// Matches the oldest outstanding Note On for this pitch, including
    /// Note Ons whose voices have since been stolen.
    pub fn note_off(&mut self, note: u8) {
        self.release_note(note, None);
    }

    fn release_note(&mut self, note: u8, member: Option<usize>) {
        let mod_release = self.mod_release_frames();
        let notes = match member {
            Some(index) => &mut self.members[index].notes,
            None => &mut self.notes,
        };
        let Some(tracker) = notes.get_mut(usize::from(note)) else {
            return;
        };
        if tracker.off == tracker.on {
            return;
        }
        let note_id = tracker.off;
        tracker.off += 1;
        if let Some(voice) = self
            .voices
            .iter_mut()
            .filter_map(|slot| slot.voice.as_mut())
            .find(|voice| {
                voice.note == note
                    && voice.expression.as_ref().map(|expr| expr.member) == member
                    && voice.note_id == note_id
                    && !voice.pedal_held
                    && !matches!(voice.envelope, Envelope::Release { .. })
            })
        {
            if self.sustain_pedal {
                voice.pedal_held = true;
            } else {
                self.order += 1;
                voice.release(self.release_frames, mod_release, self.order);
            }
        }
    }

    /// Applies the manager bend range (two semitones by default) with a 5 ms ramp.
    pub fn pitch_bend(&mut self, position: i16) {
        let position = position.clamp(-8192, 8191);
        let full_scale = if position < 0 { 8192.0 } else { 8191.0 };
        self.set_bend_ratio(f64::from(position) / full_scale);
    }

    /// Applies the full 32-bit MIDI 2.0 pitch wheel around 0x80000000.
    pub fn pitch_bend_32(&mut self, position: u32) {
        let bend = crate::midi::centered(f64::from(position), 2_147_483_648.0, f64::from(u32::MAX));
        self.set_bend_ratio(bend);
    }

    fn set_bend_ratio(&mut self, bend: f64) {
        self.manager_wheel = bend;
        self.pitch_ratio.set(
            (f64::from(self.manager_range) * bend / 12.0).exp2(),
            self.fade_frames,
        );
    }

    /// Keeps released keys sounding until the pedal rises.
    pub fn set_sustain_pedal(&mut self, down: bool) {
        if self.sustain_pedal == down {
            return;
        }
        self.sustain_pedal = down;
        if !down {
            let mod_release = self.mod_release_frames();
            for voice in self
                .voices
                .iter_mut()
                .filter_map(|slot| slot.voice.as_mut())
            {
                if voice.pedal_held {
                    voice.pedal_held = false;
                    self.order += 1;
                    voice.release(self.release_frames, mod_release, self.order);
                }
            }
        }
    }

    /// Releases all keys, honoring the sustain pedal and patch release time.
    pub fn all_notes_off(&mut self) {
        let mod_release = self.mod_release_frames();
        for member in &mut self.members {
            member.notes.fill(NoteOrder::default());
        }
        self.notes.fill(NoteOrder::default());
        for voice in self
            .voices
            .iter_mut()
            .filter_map(|slot| slot.voice.as_mut())
        {
            if !matches!(voice.envelope, Envelope::Release { .. }) {
                if self.sustain_pedal {
                    voice.pedal_held = true;
                } else {
                    self.order += 1;
                    voice.release(self.release_frames, mod_release, self.order);
                }
            }
        }
    }

    /// Clears outstanding notes and fades all voices after input loss.
    pub fn release(&mut self) {
        self.channel_pressure = 0.0;
        self.sustain_pedal = false;
        self.pitch_bend(0);
        self.manager_rpn = mpe::Rpn::default();
        for member in &mut self.members {
            member.reset();
        }
        self.notes.fill(NoteOrder::default());
        self.order += 1;
        for slot in &mut self.voices {
            if let Some(voice) = &mut slot.voice {
                voice.pedal_held = false;
                voice.release(self.fade_frames, self.fade_frames, self.order);
            }
        }
    }

    /// Clears all voices and tails immediately when there is no PCM stream.
    pub fn reset_voices(&mut self) {
        self.channel_pressure = 0.0;
        self.sustain_pedal = false;
        self.manager_wheel = 0.0;
        self.pitch_ratio = Ramp::new(1.0);
        self.all_sound_off();
        self.reset_member_controllers();
    }

    /// Silences all voices immediately, preserving controller positions.
    pub fn all_sound_off(&mut self) {
        for member in &mut self.members {
            member.notes.fill(NoteOrder::default());
        }
        self.notes.fill(NoteOrder::default());
        for slot in &mut self.voices {
            slot.voice = None;
            slot.tail = Ramp::new(0.0);
        }
    }

    /// Whether a voice or a short voice-stealing tail can still produce audio.
    pub fn has_audio(&self) -> bool {
        self.voices
            .iter()
            .any(|slot| slot.voice.is_some() || slot.tail.value != 0.0)
    }

    pub fn advance_silence(&mut self, frames: usize) {
        debug_assert!(!self.has_audio());
        self.filter_output.advance(frames);
        if let Some(modulation) = &mut self.modulation {
            modulation.advance(frames);
        }
        for ramp in [
            &mut self.filter,
            &mut self.filter_resonance,
            &mut self.filter_drive,
            &mut self.gain,
            &mut self.sustain,
            &mut self.saw_mix,
            &mut self.pitch_ratio,
        ] {
            ramp.advance(frames);
        }
    }

    /// Fills normalized mono PCM without heap allocations or hardware access.
    pub fn render(&mut self, output: &mut [f32]) {
        for sample in output {
            let filter = self.filter.tick();
            let prepared_ladder = if self.analog {
                Some((
                    LadderFrame::new(
                        filter,
                        self.filter_resonance.tick(),
                        self.filter_drive.tick(),
                    ),
                    self.filter_output.tick(),
                ))
            } else {
                None
            };
            let gain = self.gain.tick();
            let sustain = self.sustain.tick();
            let saw_mix = self.saw_mix.tick();
            let pitch_ratio = self.pitch_ratio.tick();
            let modulation = self.modulation.as_mut().map(modulation::Controls::tick);
            let mut mixed = 0.0;
            for slot in &mut self.voices {
                mixed += slot.tail.tick();
                let Some(voice) = &mut slot.voice else {
                    continue;
                };
                if !voice
                    .envelope
                    .next_level(&mut voice.level, sustain, self.decay_frames)
                {
                    slot.voice = None;
                    continue;
                }
                let (pitch_ratio, filter, velocity) = if let Some(expr) = &mut voice.expression {
                    (
                        pitch_ratio * expr.bend.tick(),
                        expr.filter.tick(),
                        voice.velocity * expr.gain.tick(),
                    )
                } else {
                    (pitch_ratio, filter, voice.velocity)
                };
                let velocity = velocity * voice.pressure_gain.tick();
                let step = voice.step * pitch_ratio;
                let (signal, filter) = if let Some(modulation) = &modulation {
                    modulation.oscillate(voice, self.tables, step, saw_mix, filter)
                } else {
                    let signal = self.tables.oscillator(voice.phase, saw_mix, || {
                        self.tables.saw(voice.phase, voice.saw_table)
                    });
                    voice.phase += step.min(0.499_999);
                    if voice.phase >= 1.0 {
                        voice.phase -= 1.0;
                    }
                    (signal, filter)
                };
                if let (Some(ladder), Some((frame, output))) = (&mut voice.ladder, &prepared_ladder)
                {
                    let filtered = ladder.process(signal, filter, frame, output);
                    voice.last = saturate_voice(filtered * velocity * voice.level);
                } else {
                    voice.filtered += filter * (signal - voice.filtered);
                    voice.last = voice.filtered * velocity * voice.level;
                }
                mixed += voice.last;
            }
            let scaled = mixed * gain * f64::from(HEADROOM);
            let knee = f64::from(KNEE);
            let excess = scaled.abs() - knee;
            *sample = (if excess > 0.0 {
                let span = f64::from(LIMIT) - knee;
                (knee + span * (excess / (span + excess))).copysign(scaled)
            } else {
                scaled
            }) as f32;
        }
    }

    fn frames(sample_rate: f64, ms: f64) -> u32 {
        ((sample_rate * ms / 1_000.0).ceil() as u32).max(1)
    }

    fn mod_release_frames(&self) -> u32 {
        self.modulation
            .as_ref()
            .map_or(self.release_frames, |modulation| modulation.release_frames)
    }

    fn filter_coefficient(sample_rate: f64, cutoff: f64, analog: bool) -> f64 {
        if analog {
            return Ladder::coefficient(sample_rate, cutoff);
        }
        1.0 - (-std::f64::consts::TAU * cutoff.min(sample_rate * 0.45) / sample_rate).exp()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held(synth: &PolySynth, note: u8) -> usize {
        synth
            .voices
            .iter()
            .filter_map(|slot| slot.voice.as_ref())
            .filter(|voice| {
                voice.note == note && !matches!(voice.envelope, Envelope::Release { .. })
            })
            .count()
    }

    #[test]
    fn ninth_note_steals_oldest_held_or_oldest_releasing_voice() {
        let mut synth = PolySynth::new(48_000).unwrap();
        for note in 60..68 {
            synth.note_on(note, 127);
        }
        assert_eq!(synth.active_voice_count(), VOICE_COUNT);
        synth.note_on(68, 127);
        assert_eq!(synth.active_voice_count(), VOICE_COUNT);
        assert_eq!(held(&synth, 60), 0);
        assert_eq!(held(&synth, 68), 1);

        synth.note_off(65);
        synth.note_off(63);
        synth.note_on(69, 127);
        assert!(
            synth
                .voices
                .iter()
                .filter_map(|slot| slot.voice.as_ref())
                .all(|voice| voice.note != 65)
        );
        assert!(
            synth
                .voices
                .iter()
                .filter_map(|slot| slot.voice.as_ref())
                .any(|voice| voice.note == 63)
        );
        assert_eq!(held(&synth, 61), 1);
    }

    #[test]
    fn repeated_note_offs_release_same_pitch_in_press_order() {
        let mut synth = PolySynth::new(48_000).unwrap();
        synth.note_on(69, 127);
        synth.note_on(69, 100);
        synth.render(&mut [0.0; 480]);
        assert_eq!(held(&synth, 69), 2);
        synth.note_off(69);
        assert_eq!(held(&synth, 69), 1);
        assert!(
            synth.voices[0]
                .voice
                .as_ref()
                .is_some_and(|voice| matches!(voice.envelope, Envelope::Release { .. }))
        );
        let mut pcm = [0.0; 480];
        synth.render(&mut pcm);
        assert!(pcm[240..].iter().any(|&sample| sample != 0.0));
        synth.note_on(69, 0);
        synth.render(&mut pcm);
        assert!(pcm[239..].iter().all(|&sample| sample == 0.0));
    }

    #[test]
    fn stale_note_off_cannot_stop_the_replacement_of_the_same_pitch() {
        let mut synth = PolySynth::new(48_000).unwrap();
        for note in 60..68 {
            synth.note_on(note, 127);
        }
        synth.note_on(60, 110);
        synth.note_off(60);
        assert_eq!(held(&synth, 60), 1);
        synth.note_off(60);
        assert_eq!(held(&synth, 60), 0);

        synth.release();
        synth.note_on(60, 127);
        synth.note_off(60);
        assert_eq!(held(&synth, 60), 0);
    }

    #[test]
    fn continuous_parameters_ramp_and_land_on_target() {
        let mut synth = PolySynth::new(48_000).unwrap();
        synth.note_on(69, 127);
        synth.render(&mut [0.0; 5_280]);
        let previous = [
            synth.filter.value,
            synth.gain.value,
            synth.sustain.value,
            synth.saw_mix.value,
        ];
        let parameters = Parameters {
            waveform: Waveform::Saw,
            cutoff_hz: 800.0,
            sustain: 0.35,
            gain_db: -18.0,
            ..synth.parameters()
        };
        assert!(synth.set_parameters(parameters));
        let ramps = |synth: &PolySynth| [synth.filter, synth.gain, synth.sustain, synth.saw_mix];
        assert_eq!(ramps(&synth).map(|ramp| ramp.value), previous);
        let mut start = [0.0];
        synth.render(&mut start);
        for (ramp, old) in ramps(&synth).into_iter().zip(previous) {
            assert!((ramp.value - old).abs() < (ramp.target - old).abs() / 100.0);
            assert_ne!(ramp.value, old);
        }
        assert!(start[0].is_finite());
        synth.render(&mut [0.0; 479]);
        assert!(ramps(&synth).iter().all(|ramp| ramp.value == ramp.target));
        assert!(!synth.set_parameters(Parameters {
            gain_db: f64::NAN,
            ..parameters
        }));
        assert_eq!(synth.parameters(), parameters);
    }

    #[test]
    fn filter_mode_and_slope_ramp_without_restarting_the_held_voice() {
        use crate::midi::Message;

        let mut synth = PolySynth::new_analog(48_000).unwrap();
        synth.note_on(60, 100);
        synth.render(&mut [0.0; 480]);
        let note_id = synth.voices[0].voice.as_ref().unwrap().note_id;

        synth.apply_midi(Message::ControlChange {
            number: 12,
            value: 63,
        });
        assert_eq!(synth.parameters().filter_slope, FilterSlope::Db12);
        assert!(matches!(
            synth.filter_output.output(),
            LadderOutput::Weighted([0.0, 0.0, 0.0, 0.0, 1.0])
        ));
        synth.render(&mut [0.0; 240]);
        let LadderOutput::Weighted(midway) = synth.filter_output.output() else {
            panic!("slope should be crossfading");
        };
        assert!((midway[2] - 0.5).abs() < 1e-12);

        synth.apply_midi(Message::ControlChange {
            number: 13,
            value: 43,
        });
        assert_eq!(synth.parameters().filter_mode, FilterMode::HighPass);
        synth.apply_midi(Message::Midi2ControlChange {
            number: 13,
            value: 0xaa00_0000,
        });
        assert_eq!(synth.parameters().filter_mode, FilterMode::BandPass);

        synth.apply_midi(Message::Midi2ControlChange {
            number: 12,
            value: 0x8000_0000,
        });
        assert_eq!(synth.parameters().filter_slope, FilterSlope::Db24);
        assert!(
            matches!(synth.filter_output.output(), LadderOutput::Weighted(weights) if weights == midway)
        );
        synth.render(&mut [0.0; 480]);
        assert!(matches!(
            synth.filter_output.output(),
            LadderOutput::Weighted([0.0, 0.0, 4.0, -8.0, 4.0])
        ));
        assert_eq!(synth.voices[0].voice.as_ref().unwrap().note_id, note_id);
    }

    #[test]
    fn modulation_envelope_is_independent_and_follows_the_pedal() {
        let mut synth = PolySynth::new_analog(48_000).unwrap();
        let mut patch = synth.parameters();
        patch.release_ms = 100.0;
        patch.modulation.envelope = ModulationEnvelope {
            attack_ms: 20.0,
            decay_ms: 80.0,
            sustain: 0.5,
            release_ms: 5.0,
        };
        patch.modulation.envelope_pitch_semitones = 12.0;
        assert!(synth.set_parameters(patch));
        synth.note_on(60, 100);
        synth.render(&mut [0.0; 480]);
        synth.note_on(64, 100);
        synth.render(&mut [0.0; 480]);
        assert_eq!(synth.voices[0].voice.as_ref().unwrap().mod_level, 1.0);
        assert_eq!(synth.voices[1].voice.as_ref().unwrap().mod_level, 0.5);

        synth.set_sustain_pedal(true);
        synth.note_off(60);
        synth.render(&mut [0.0; 240]);
        assert!(synth.voices[0].voice.as_ref().unwrap().mod_level > 0.9);
        synth.set_sustain_pedal(false);
        synth.render(&mut [0.0; 240]);
        let released = synth.voices[0].voice.as_ref().unwrap();
        assert!(released.mod_envelope.is_none());
        assert_eq!(released.mod_level, 0.0);
        assert!(released.level > 0.0);
        assert!(synth.voices[1].voice.as_ref().unwrap().mod_level > 0.9);
    }

    #[test]
    fn linear_cross_fm_matches_phase_integral_and_runs_through_zero() {
        for rate in [48_000, 384_000] {
            let mut synth = PolySynth::new_analog(rate).unwrap();
            let mut patch = synth.parameters();
            patch.modulation.cross_fm_depth = 1.5;
            assert!(synth.set_parameters(patch));
            synth.advance_silence(rate as usize);
            synth.note_on(69, 100);
            let carrier = 440.0 / f64::from(rate);
            let modulator = carrier * 1.004_052;
            let mut previous = 0.0;
            let mut reversed = false;
            for frame in 1..=rate / 100 {
                synth.render(&mut [0.0]);
                let time = f64::from(frame);
                let angle = std::f64::consts::TAU * modulator;
                let expected =
                    (time * carrier + 1.5 * carrier * (1.0 - (angle * time).cos()) / angle).fract();
                let phase = synth.voices[0].voice.as_ref().unwrap().phase;
                let error = (phase - expected).abs();
                assert!(
                    error.min(1.0 - error) < 2e-6,
                    "{rate}/{frame}: phase error {error}"
                );
                let difference = phase - previous;
                reversed |= (-0.5..0.0).contains(&difference);
                previous = phase;
            }
            assert!(reversed);
        }
    }

    #[test]
    fn analog_filter_midi1_and_midi2_controls_stay_bounded_during_sweeps() {
        use crate::midi::Message;
        for rate in [44_100, 48_000, 96_000, 384_000] {
            let mut synth = PolySynth::new_analog(rate).unwrap();
            let mut patch = synth.parameters();
            patch.waveform = Waveform::Saw;
            assert!(synth.set_parameters(patch));
            synth.apply_midi(Message::ControlChange {
                number: 71,
                value: 127,
            });
            synth.apply_midi(Message::Midi2ControlChange {
                number: 3,
                value: u32::MAX,
            });
            assert_eq!(synth.parameters().filter_resonance, 1.0);
            assert_eq!(synth.parameters().filter_drive_db, 24.0);
            for note in [36, 48, 55, 60, 64, 67, 69, 76] {
                synth.note_on(note, 127);
            }
            let mut block = [0.0; 512];
            for (index, value) in [0, 127, 24, 90, 12, 55, 127, 0].into_iter().enumerate() {
                let fine_value = 0x9000_0019_u32 + u32::from(value);
                synth.apply_midi(Message::Midi2ControlChange {
                    number: 14,
                    value: fine_value,
                });
                assert_eq!(
                    synth.parameters().modulation.cross_fm_depth,
                    2.0 * f64::from(fine_value) / f64::from(u32::MAX)
                );
                for number in [15, 48, 49, 50] {
                    synth.apply_midi(Message::ControlChange { number, value });
                }
                synth.apply_midi(Message::ControlChange { number: 74, value });
                synth.apply_midi(Message::ControlChange {
                    number: 12,
                    value: if index % 2 == 0 { 0 } else { 127 },
                });
                synth.apply_midi(Message::ControlChange {
                    number: 13,
                    value: [0, 64, 127][index % 3],
                });
                for _ in 0..rate.div_ceil(512 * 40) {
                    synth.render(&mut block);
                    assert!(
                        block
                            .iter()
                            .all(|sample| sample.is_finite() && sample.abs() <= LIMIT)
                    );
                }
            }
            assert_eq!(synth.filter_resonance.value, 1.0);
            assert_eq!(synth.filter_drive.value, 10.0_f64.powf(24.0 / 20.0));
        }
    }

    #[test]
    fn adsr_stage_boundaries_and_peak_limit_are_respected() {
        let mut synth = PolySynth::new(48_000).unwrap();
        assert!(synth.set_parameters(Parameters {
            attack_ms: 10.0,
            decay_ms: 20.0,
            sustain: 0.5,
            release_ms: 30.0,
            gain_db: 24.0,
            ..synth.parameters()
        }));
        for _ in 0..VOICE_COUNT {
            synth.note_on(69, 127);
        }
        let mut pcm = [0.0_f32; 960];
        synth.render(&mut pcm[..480]);
        let peak = pcm[..480]
            .iter()
            .map(|sample| sample.abs())
            .fold(0.0, f32::max);
        assert!(peak > KNEE && peak < LIMIT);
        assert_eq!(synth.voices[0].voice.as_ref().unwrap().level, 1.0);
        synth.render(&mut pcm);
        assert_eq!(synth.voices[0].voice.as_ref().unwrap().level, 0.5);
        for _ in 0..VOICE_COUNT {
            synth.note_off(69);
        }
        synth.render(&mut [0.0; 1_439]);
        assert_eq!(synth.active_voice_count(), VOICE_COUNT);
        synth.render(&mut pcm[..1]);
        assert_eq!(synth.active_voice_count(), 0);
        assert_eq!(pcm[0], 0.0);
    }

    #[test]
    fn renders_eight_voices_at_384_khz_with_correct_pitch_and_release() {
        let rate = 384_000;
        let mut synth = PolySynth::new(rate).unwrap();
        for _ in 0..VOICE_COUNT {
            synth.note_on(69, 127);
        }
        let mut pcm = vec![0.0; rate as usize / 10];
        synth.render(&mut pcm);
        let mut crossings = pcm
            .windows(2)
            .enumerate()
            .filter_map(|(frame, pair)| (pair[0] < 0.0 && pair[1] >= 0.0).then_some(frame));
        let first = crossings.next().unwrap();
        let (periods, last) = crossings.fold((0, first), |(count, _), frame| (count + 1, frame));
        let frequency = f64::from(rate) * f64::from(periods) / (last - first) as f64;
        assert!((frequency - 440.0).abs() < 0.05);
        assert_eq!(synth.active_voice_count(), VOICE_COUNT);
        assert!(pcm.iter().all(|sample| sample.abs() <= LIMIT));

        for _ in 0..VOICE_COUNT {
            synth.note_off(69);
        }
        synth.render(&mut pcm[..1919]);
        assert_eq!(synth.active_voice_count(), VOICE_COUNT);
        synth.render(&mut pcm[..1]);
        assert_eq!(synth.active_voice_count(), 0);
        assert_eq!(pcm[0], 0.0);
    }

    #[test]
    fn saw_table_keeps_harmonics_below_nyquist_and_filters_high_frequency() {
        let mut synth = PolySynth::new(48_000).unwrap();
        assert!(synth.set_parameters(Parameters {
            waveform: Waveform::Saw,
            ..synth.parameters()
        }));
        synth.note_on(105, 127); // A7, 3520 Hz
        let voice = synth.voices[0].voice.as_ref().unwrap();
        assert!(voice.step * ((1 << voice.saw_table) as f64) < 0.5);
        synth.render(&mut [0.0; 5_280]);
        let mut wide = [0.0; 2_400];
        synth.render(&mut wide);
        let component = |hz: f32| {
            let (mut real, mut imag) = (0.0, 0.0);
            for (frame, sample) in wide.iter().enumerate() {
                let (sin, cos) = (TAU * hz * frame as f32 / 48_000.0).sin_cos();
                real += sample * cos;
                imag += sample * sin;
            }
            (real * real + imag * imag).sqrt() / wide.len() as f32
        };
        assert!(component(7_040.0) > 0.01, "saw includes a second harmonic");
        assert!(
            component(23_360.0) < 0.0001,
            "seventh harmonic must not alias"
        );
        assert!(synth.set_parameters(Parameters {
            cutoff_hz: 150.0,
            ..synth.parameters()
        }));
        synth.render(&mut [0.0; 960]);
        let mut filtered = [0.0; 2_400];
        synth.render(&mut filtered);
        let energy = |pcm: &[f32]| pcm.iter().map(|sample| sample * sample).sum::<f32>();
        assert!(energy(&filtered) < energy(&wide) * 0.01);
    }
}
