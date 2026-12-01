//! WAV playback, PCM recording and frame-based clip editing.
mod clip;
mod resample;

use clip::{Sample, Samples};
use resample::{SincTable, Window};

pub use clip::{Clip, Recorder};

use crate::{audio::StereoFrame, ramp::Ramp};
use serde::Deserialize;
use std::{
    collections::HashMap,
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::Arc,
};

const VOICES: usize = 8;
const MAX_ZONES: usize = 2048;
const MAX_BANK_FRAMES: usize = 32_000_000;
const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;

fn invalid(message: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.to_string())
}

/// A forward loop in source frames. The end frame is exclusive.
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Loop {
    pub start: usize,
    pub end: usize,
    #[serde(default)]
    pub crossfade_frames: usize,
}

/// One exact MIDI key and an inclusive 7-bit velocity range. The original
/// normalized velocity still controls playback gain at full MIDI resolution.
pub struct Zone {
    pub note: u8,
    pub velocity_min: u8,
    pub velocity_max: u8,
    pub clip: Arc<Clip>,
    pub playback_loop: Option<Loop>,
}

/// A shared sample mapped across an inclusive key range. The root note
/// sets the sample's original pitch and may lie outside the mapped keys.
pub struct MappedZone {
    pub keys: std::ops::RangeInclusive<u8>,
    pub zone: Zone,
    pub envelope: Envelope,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Envelope {
    pub attack_ms: f64,
    pub release_ms: f64,
}

impl Default for Envelope {
    fn default() -> Self {
        Self {
            attack_ms: 1.0,
            release_ms: 5.0,
        }
    }
}

/// A keyboard mapping with an explicit attack, decay, sustain and release.
pub struct AdsrZone {
    pub mapping: MappedZone,
    pub decay_ms: f64,
    pub sustain_level: f64,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct AdsrSettings {
    attack_ms: f64,
    decay_ms: f64,
    sustain_level: f64,
    release_ms: f64,
}

impl Default for AdsrSettings {
    fn default() -> Self {
        let envelope = Envelope::default();
        Self {
            attack_ms: envelope.attack_ms,
            decay_ms: 0.0,
            sustain_level: 1.0,
            release_ms: envelope.release_ms,
        }
    }
}

struct VoiceEnvelope {
    gain: Ramp,
    sustain_gain: f64,
    decay_frames: u32,
    release_frames: u32,
    attacking: bool,
    releasing: bool,
}

impl VoiceEnvelope {
    fn new(settings: AdsrSettings, rate: f64, velocity: f64) -> Self {
        let frames = |ms: f64| (ms * rate / 1_000.0).ceil() as u32;
        let attack = frames(settings.attack_ms);
        let sustain_gain = velocity * settings.sustain_level;
        let mut envelope = Self {
            gain: Ramp::new(0.0),
            sustain_gain,
            decay_frames: frames(settings.decay_ms),
            release_frames: frames(settings.release_ms).max(1),
            attacking: attack != 0 && sustain_gain != velocity,
            releasing: false,
        };
        if attack == 0 {
            envelope.gain = Ramp::new(velocity);
            envelope.decay();
        } else {
            envelope.gain.set(velocity, attack);
        }
        envelope
    }

    fn decay(&mut self) {
        self.attacking = false;
        if self.decay_frames == 0 {
            self.gain = Ramp::new(self.sustain_gain);
        } else {
            self.gain.set(self.sustain_gain, self.decay_frames);
        }
    }

    fn release(&mut self) {
        if !self.releasing {
            self.attacking = false;
            self.releasing = true;
            // Restart from the current gain even when decay was already aimed at zero.
            self.gain = Ramp::new(self.gain.value);
            self.gain.set(0.0, self.release_frames);
        }
    }

    fn tick(&mut self) -> f64 {
        let gain = self.gain.tick();
        if self.attacking && gain == self.gain.target {
            self.decay();
        }
        gain
    }

    fn is_silent(&self) -> bool {
        self.gain.value == 0.0 && self.gain.target == 0.0
    }
}

struct Layer {
    playback_rate: f64,
    envelope: AdsrSettings,
    min: u8,
    max: u8,
    clip: Arc<Clip>,
    playback_loop: Option<Loop>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    #[serde(default)]
    interpolation: Interpolation,
    zones: Vec<FileZone>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileZone {
    note: u8,
    key_min: Option<u8>,
    key_max: Option<u8>,
    #[serde(default)]
    envelope: AdsrSettings,
    wav: PathBuf,
    #[serde(default = "min_velocity")]
    velocity_min: u8,
    #[serde(default = "max_velocity")]
    velocity_max: u8,
    #[serde(default, rename = "loop")]
    playback_loop: Option<Loop>,
}

fn min_velocity() -> u8 {
    1
}

fn max_velocity() -> u8 {
    127
}

/// Optional band-limited interpolation for voices that can downsample.
#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Interpolation {
    #[default]
    Linear,
    WindowedSinc,
}

const MAX_PITCH_RATIO: f64 = 2.0;

/// Startup-only cache shared by live routes and song tracks. Dropping the cache
/// leaves the prepared banks and their clips owned by the active samplers.
#[derive(Default)]
pub struct BankCache {
    // Relative WAV paths resolve against the directory of the supplied manifest,
    // including when the manifest itself is a symlink.
    banks: HashMap<(PathBuf, PathBuf), Arc<Bank>>,
    clips: HashMap<PathBuf, Arc<Clip>>,
}

impl BankCache {
    pub fn load(&mut self, path: impl AsRef<Path>) -> io::Result<Arc<Bank>> {
        let path = path.as_ref();
        let directory = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let key = (path.canonicalize()?, directory.canonicalize()?);
        if let Some(bank) = self.banks.get(&key) {
            return Ok(Arc::clone(bank));
        }
        let bank = Arc::new(Bank::load_with_clips(path, &mut self.clips)?);
        self.banks.insert(key, Arc::clone(&bank));
        Ok(bank)
    }

    /// Bytes of decoded stereo PCM, counted once per source WAV.
    pub fn pcm_bytes(&self) -> u64 {
        self.clips
            .values()
            .map(|clip| clip.frame_count() as u64 * size_of::<StereoFrame>() as u64)
            .sum()
    }
}

/// Immutable sample data shared across independently playable MIDI routes.
pub struct Bank {
    keys: [Vec<Layer>; 128],
    sinc: Option<SincTable>,
}

impl Bank {
    pub fn new(zones: Vec<Zone>) -> io::Result<Self> {
        Self::with_mappings(
            zones
                .into_iter()
                .map(|zone| MappedZone {
                    keys: zone.note..=zone.note,
                    zone,
                    envelope: Envelope::default(),
                })
                .collect(),
        )
    }

    pub fn with_mappings(zones: Vec<MappedZone>) -> io::Result<Self> {
        Self::with_adsr_mappings(
            zones
                .into_iter()
                .map(|mapping| AdsrZone {
                    mapping,
                    decay_ms: 0.0,
                    sustain_level: 1.0,
                })
                .collect(),
        )
    }

    pub fn with_adsr_mappings(zones: Vec<AdsrZone>) -> io::Result<Self> {
        if zones.is_empty() || zones.len() > MAX_ZONES {
            return Err(invalid("invalid number of sampler zones"));
        }
        let mut keys: [Vec<Layer>; 128] = std::array::from_fn(|_| Vec::new());
        for AdsrZone {
            mapping:
                MappedZone {
                    keys: range,
                    zone,
                    envelope,
                },
            decay_ms,
            sustain_level,
        } in zones
        {
            let envelope = AdsrSettings {
                attack_ms: envelope.attack_ms,
                release_ms: envelope.release_ms,
                decay_ms,
                sustain_level,
            };
            if range.is_empty() || *range.end() > 127 || zone.note > 127 {
                return Err(invalid("invalid MIDI key range or root note"));
            }
            if !(0.0..=10_000.0).contains(&envelope.attack_ms)
                || !(0.0..=10_000.0).contains(&envelope.decay_ms)
                || !(0.0..=10_000.0).contains(&envelope.release_ms)
                || !(0.0..=1.0).contains(&envelope.sustain_level)
            {
                return Err(invalid(
                    "sampler envelope times must be 0–10000 ms and sustain level 0–1",
                ));
            }
            if zone.velocity_min == 0
                || zone.velocity_min > zone.velocity_max
                || zone.velocity_max > 127
                || zone.clip.frame_count() == 0
            {
                return Err(invalid(format!(
                    "invalid velocity or empty sample for note {}",
                    zone.note
                )));
            }
            if let Some(region) = zone.playback_loop {
                if region.start >= region.end
                    || region.end > zone.clip.frame_count()
                    || region.crossfade_frames > (region.end - region.start) / 2
                {
                    return Err(invalid(format!(
                        "invalid sample loop for note {}",
                        zone.note
                    )));
                }
            }
            for key in range {
                let layers = &mut keys[usize::from(key)];
                if layers
                    .iter()
                    .any(|layer| zone.velocity_min <= layer.max && layer.min <= zone.velocity_max)
                {
                    return Err(invalid(format!(
                        "overlapping velocity ranges for note {key}"
                    )));
                }
                let semitones = f64::from(key) - f64::from(zone.note);
                layers.push(Layer {
                    playback_rate: f64::from(zone.clip.sample_rate())
                        * 2.0_f64.powf(semitones / 12.0),
                    envelope,
                    min: zone.velocity_min,
                    max: zone.velocity_max,
                    clip: Arc::clone(&zone.clip),
                    playback_loop: zone.playback_loop,
                });
            }
        }
        for layers in &mut keys {
            layers.sort_unstable_by_key(|layer| layer.max);
        }
        Ok(Self { keys, sinc: None })
    }

    /// Selects interpolation and builds the coefficient table off the audio thread.
    pub fn with_interpolation(mut self, interpolation: Interpolation) -> Self {
        self.sinc = match interpolation {
            Interpolation::Linear => None,
            Interpolation::WindowedSinc => Some(SincTable::new()),
        };
        self
    }

    /// Loads and validates all WAVs before playback. Paths are relative to the
    /// manifest. References to the same file share decoded storage.
    pub fn load(path: impl AsRef<Path>) -> io::Result<Self> {
        Self::load_with_clips(path.as_ref(), &mut HashMap::new())
    }

    fn load_with_clips(path: &Path, shared: &mut HashMap<PathBuf, Arc<Clip>>) -> io::Result<Self> {
        let directory = path.parent().unwrap_or(Path::new("."));
        let mut bytes = Vec::new();
        File::open(path)?
            .take(MAX_MANIFEST_BYTES + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_MANIFEST_BYTES {
            return Err(invalid("sample bank manifest exceeds size limit"));
        }
        let manifest: Manifest = serde_json::from_slice(&bytes).map_err(invalid)?;
        if manifest.zones.len() > MAX_ZONES {
            return Err(invalid("sample bank has too many zones"));
        }
        let mut zones = Vec::with_capacity(manifest.zones.len());
        let mut clips: HashMap<PathBuf, Arc<Clip>> = HashMap::new();
        let mut remaining = MAX_BANK_FRAMES;
        for zone in manifest.zones {
            let wav = directory.join(zone.wav).canonicalize()?;
            let clip = match clips.get(&wav) {
                Some(clip) => Arc::clone(clip),
                None => {
                    let clip = match shared.get(&wav) {
                        Some(clip) => Arc::clone(clip),
                        None => {
                            Arc::new(Clip::read_wav_limited(&wav, remaining).map_err(|error| {
                                io::Error::new(error.kind(), format!("{}: {error}", wav.display()))
                            })?)
                        }
                    };
                    remaining = remaining
                        .checked_sub(clip.frame_count())
                        .ok_or_else(|| invalid("sample bank exceeds its decoded frame limit"))?;
                    clips.insert(wav, Arc::clone(&clip));
                    clip
                }
            };
            let keys = match (zone.key_min, zone.key_max) {
                (None, None) => zone.note..=zone.note,
                (Some(low), Some(high)) => low..=high,
                _ => return Err(invalid("sampler zone requires both key_min and key_max")),
            };
            zones.push(AdsrZone {
                decay_ms: zone.envelope.decay_ms,
                sustain_level: zone.envelope.sustain_level,
                mapping: MappedZone {
                    keys,
                    envelope: Envelope {
                        attack_ms: zone.envelope.attack_ms,
                        release_ms: zone.envelope.release_ms,
                    },
                    zone: Zone {
                        note: zone.note,
                        velocity_min: zone.velocity_min,
                        velocity_max: zone.velocity_max,
                        clip,
                        playback_loop: zone.playback_loop,
                    },
                },
            });
        }
        let bank = Self::with_adsr_mappings(zones)?.with_interpolation(manifest.interpolation);
        shared.extend(clips);
        Ok(bank)
    }
}

struct Voice {
    note: u8,
    layer: usize,
    base_step: f64,
    kernel: Option<usize>,
    looped: bool,
    step: Ramp,
    position: f64,
    envelope: VoiceEnvelope,
    released: bool,
    one_shot: bool,
    order: u64,
}

struct Slot {
    voice: Option<Voice>,
    last: [f64; 2],
    tail: [f64; 2],
    fade: Ramp,
}

impl Slot {
    fn new() -> Self {
        Self {
            voice: None,
            last: [0.0; 2],
            tail: [0.0; 2],
            fade: Ramp::new(0.0),
        }
    }
}

/// Eight-voice stereo sampler. Events and rendering perform no allocation,
/// locking, reference-count operations or file I/O.
pub struct Sampler {
    bank: Arc<Bank>,
    slots: [Slot; VOICES],
    rate: f64,
    pitch_ratio: f64,
    bend_limit: f64,
    attack: u32,
    release: u32,
    sustain: bool,
    order: u64,
}

impl Sampler {
    pub fn new(bank: Arc<Bank>, rate: u32) -> Option<Self> {
        Self::with_bend_limit(bank, rate, MAX_PITCH_RATIO)
    }

    /// Sets the symmetric bend limit as a ratio above unity.
    pub fn with_bend_limit(bank: Arc<Bank>, rate: u32, bend_limit: f64) -> Option<Self> {
        if !(1..=384_000).contains(&rate) || !(1.0..=MAX_PITCH_RATIO).contains(&bend_limit) {
            return None;
        }
        Some(Self {
            bank,
            rate: f64::from(rate),
            pitch_ratio: 1.0,
            bend_limit,
            slots: std::array::from_fn(|_| Slot::new()),
            attack: rate.div_ceil(1000),
            release: rate.div_ceil(200),
            sustain: false,
            order: 0,
        })
    }

    pub fn note_on(&mut self, note: u8, velocity: f64) {
        if velocity == 0.0 {
            self.note_off(note);
            return;
        }
        self.start(note, velocity, false);
    }

    /// Triggers a sample through to its end, independent of MIDI key releases and loops.
    pub fn trigger(&mut self, note: u8, velocity: f64) {
        self.start(note, velocity, true);
    }

    fn start(&mut self, note: u8, velocity: f64, one_shot: bool) {
        if !(velocity > 0.0 && velocity <= 1.0) {
            return;
        }
        let Some(layers) = self.bank.keys.get(usize::from(note)) else {
            return;
        };
        let selector = ((velocity * 127.0).round() as u8).max(1);
        let index = layers.partition_point(|layer| layer.max < selector);
        let Some(layer) = layers.get(index).filter(|layer| selector >= layer.min) else {
            return;
        };
        self.order = self.order.wrapping_add(1);
        let now = self.order;
        let slot = self
            .slots
            .iter_mut()
            .min_by_key(|slot| {
                slot.voice
                    .as_ref()
                    .map_or((0, std::cmp::Reverse(0)), |voice| {
                        (
                            if voice.released { 1 } else { 2 },
                            std::cmp::Reverse(now.wrapping_sub(voice.order)),
                        )
                    })
            })
            .expect("fixed sampler voice pool");
        let residual = slot.fade.value;
        slot.tail = [
            slot.last[0] + slot.tail[0] * residual,
            slot.last[1] + slot.tail[1] * residual,
        ];
        slot.fade = Ramp::new(if slot.tail == [0.0; 2] { 0.0 } else { 1.0 });
        slot.fade.set(0.0, self.release);
        slot.last = [0.0; 2];
        let base_step = layer.playback_rate / self.rate;
        let ratio = if one_shot { 1.0 } else { self.pitch_ratio };
        slot.voice = Some(Voice {
            note,
            layer: index,
            base_step,
            kernel: self.bank.sinc.as_ref().and_then(|_| {
                SincTable::select(base_step * if one_shot { 1.0 } else { self.bend_limit })
            }),
            looped: false,
            step: Ramp::new(base_step * ratio),
            position: 0.0,
            envelope: VoiceEnvelope::new(layer.envelope, self.rate, velocity),
            released: false,
            one_shot,
            order: now,
        });
    }

    /// Smooths channel pitch changes over 5 ms. Sequenced hits keep their mapped pitch.
    pub fn set_pitch_ratio(&mut self, ratio: f64) {
        if !(self.bend_limit.recip()..=self.bend_limit).contains(&ratio) {
            return;
        }
        self.pitch_ratio = ratio;
        for voice in self
            .slots
            .iter_mut()
            .filter_map(|slot| slot.voice.as_mut())
            .filter(|voice| !voice.one_shot)
        {
            voice.step.set(voice.base_step * ratio, self.release);
        }
    }

    pub fn note_off(&mut self, note: u8) {
        for voice in self
            .slots
            .iter_mut()
            .filter_map(|slot| slot.voice.as_mut())
            .filter(|voice| !voice.one_shot && voice.note == note)
        {
            voice.released = true;
            if !self.sustain {
                voice.envelope.release();
            }
        }
    }

    pub fn sustain(&mut self, enabled: bool) {
        self.sustain = enabled;
        if !enabled {
            for voice in self
                .slots
                .iter_mut()
                .filter_map(|slot| slot.voice.as_mut())
                .filter(|voice| voice.released)
            {
                voice.envelope.release();
            }
        }
    }

    pub fn active_voice_count(&self) -> usize {
        self.slots
            .iter()
            .filter(|slot| slot.voice.is_some() || slot.fade.value > 0.0)
            .count()
    }

    pub fn reset(&mut self) {
        self.slots = std::array::from_fn(|_| Slot::new());
        self.sustain = false;
        self.pitch_ratio = 1.0;
    }

    /// Float32 adapter for existing instruments and effects.
    pub fn render(&mut self, output: &mut [StereoFrame]) {
        let mut scratch = [[0.0; 2]; 128];
        for dest in output.chunks_mut(scratch.len()) {
            let block = &mut scratch[..dest.len()];
            self.render_f64(block);
            for (frame, sample) in dest.iter_mut().zip(block) {
                *frame = sample.map(|x| x as f32);
            }
        }
    }

    /// Normalized stereo with full signed PCM32 source precision across all voices.
    pub fn render_f64(&mut self, output: &mut [[f64; 2]]) {
        output.fill([0.0; 2]);
        for slot in &mut self.slots {
            if slot.fade.value > 0.0 {
                for frame in output.iter_mut().take(self.release as usize) {
                    let gain = slot.fade.tick();
                    frame[0] += slot.tail[0] * gain;
                    frame[1] += slot.tail[1] * gain;
                    if gain == 0.0 {
                        break;
                    }
                }
            }
            let Some(voice) = &slot.voice else { continue };
            let layer = &self.bank.keys[usize::from(voice.note)][voice.layer];
            match &layer.clip.samples {
                Samples::Float(frames) => render_layer(
                    slot,
                    layer,
                    frames,
                    self.bank.sinc.as_ref(),
                    self.attack,
                    output,
                ),
                Samples::Pcm32(frames) => render_layer(
                    slot,
                    layer,
                    frames,
                    self.bank.sinc.as_ref(),
                    self.attack,
                    output,
                ),
            }
        }
    }
}

fn render_layer<T: Sample>(
    slot: &mut Slot,
    layer: &Layer,
    frames: &[[T; 2]],
    table: Option<&SincTable>,
    end_fade_frames: u32,
    output: &mut [[f64; 2]],
) {
    let voice = slot.voice.as_mut().expect("active sampler voice");
    let playback_loop = if voice.one_shot {
        None
    } else {
        layer.playback_loop
    };
    let end = playback_loop.map_or(frames.len(), |region| region.end);

    let sinc = voice.kernel.zip(table);
    let periodic = playback_loop
        .filter(|region| region.crossfade_frames == 0)
        .map(|region| region.start);
    for frame in output.iter_mut() {
        let gain = voice.envelope.tick();
        let step = voice.step.tick();
        if voice.position >= end as f64 || (gain == 0.0 && voice.envelope.is_silent()) {
            slot.voice = None;
            slot.last = [0.0; 2];
            break;
        }
        let mut sample = if let Some((kernel, table)) = sinc {
            table.sample(
                kernel,
                frames,
                voice.position,
                Window {
                    start: if voice.looped {
                        playback_loop.map_or(0, |region| region.start)
                    } else {
                        0
                    },
                    end,
                    loop_start: periodic,
                },
            )
        } else {
            let i = voice.position as usize;
            let next = if i + 1 < end {
                i + 1
            } else {
                periodic.unwrap_or(i)
            };
            interpolate(frames[i], frames[next], voice.position.fract())
        };
        let mut level = gain;
        if let Some(region) = playback_loop {
            let fade_start = (region.end - region.crossfade_frames) as f64;
            if voice.position >= fade_start && region.crossfade_frames > 0 {
                let offset = voice.position - fade_start;
                let head = if let Some((kernel, table)) = sinc {
                    table.sample(
                        kernel,
                        frames,
                        region.start as f64 + offset,
                        Window {
                            start: region.start,
                            end,
                            loop_start: None,
                        },
                    )
                } else {
                    let j = region.start + offset as usize;
                    interpolate(frames[j], frames[j + 1], offset.fract())
                };
                let blend = offset / region.crossfade_frames as f64;
                for ch in 0..2 {
                    sample[ch] += (head[ch] - sample[ch]) * blend;
                }
            }
            voice.position += step;
            if voice.position >= end as f64 {
                voice.looped = true;
                let start = (region.start + region.crossfade_frames) as f64;
                let overshoot = voice.position - end as f64;
                let length = end as f64 - start;
                voice.position = start
                    + if overshoot < length {
                        overshoot
                    } else {
                        overshoot % length
                    };
            }
        } else {
            let end_fade = (step * f64::from(end_fade_frames)).max(1.0);
            let remaining = end as f64 - voice.position;
            if remaining < end_fade {
                level *= remaining / end_fade;
            }
            voice.position += step;
        }
        slot.last = [sample[0] * level, sample[1] * level];
        frame[0] += slot.last[0];
        frame[1] += slot.last[1];
    }
}

fn interpolate<T: Sample>(a: [T; 2], b: [T; 2], amount: f64) -> [f64; 2] {
    let a = a.map(Sample::normalized);
    let b = b.map(Sample::normalized);
    [a[0] + (b[0] - a[0]) * amount, a[1] + (b[1] - a[1]) * amount]
}
