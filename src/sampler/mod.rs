//! WAV playback, PCM recording and frame-based clip editing.
mod clip;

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

struct Layer {
    min: u8,
    max: u8,
    clip: Arc<Clip>,
    playback_loop: Option<Loop>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    zones: Vec<FileZone>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileZone {
    note: u8,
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

/// Immutable sample data shared across independently playable MIDI routes.
pub struct Bank {
    keys: [Vec<Layer>; 128],
}

impl Bank {
    pub fn new(zones: Vec<Zone>) -> io::Result<Self> {
        if zones.is_empty() || zones.len() > MAX_ZONES {
            return Err(invalid("invalid number of sampler zones"));
        }
        let mut keys: [Vec<Layer>; 128] = std::array::from_fn(|_| Vec::new());
        for zone in zones {
            let Some(layers) = keys.get_mut(usize::from(zone.note)) else {
                return Err(invalid("sampler note outside MIDI range"));
            };
            if zone.velocity_min == 0
                || zone.velocity_min > zone.velocity_max
                || zone.velocity_max > 127
                || zone.clip.frames().is_empty()
            {
                return Err(invalid(format!(
                    "invalid velocity or empty sample for note {}",
                    zone.note
                )));
            }
            if let Some(region) = zone.playback_loop {
                if region.start >= region.end
                    || region.end > zone.clip.frames().len()
                    || region.crossfade_frames > (region.end - region.start) / 2
                {
                    return Err(invalid(format!(
                        "invalid sample loop for note {}",
                        zone.note
                    )));
                }
            }
            if layers
                .iter()
                .any(|layer| zone.velocity_min <= layer.max && layer.min <= zone.velocity_max)
            {
                return Err(invalid(format!(
                    "overlapping velocity ranges for note {}",
                    zone.note
                )));
            }
            layers.push(Layer {
                min: zone.velocity_min,
                max: zone.velocity_max,
                clip: zone.clip,
                playback_loop: zone.playback_loop,
            });
        }
        for layers in &mut keys {
            layers.sort_unstable_by_key(|layer| layer.max);
        }
        Ok(Self { keys })
    }

    /// Loads and validates all WAVs before playback. Paths are relative to the
    /// manifest. References to the same file share decoded storage.
    pub fn load(path: impl AsRef<Path>) -> io::Result<Self> {
        let path = path.as_ref();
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
                    let decoded = Clip::read_wav_limited(&wav, remaining).map_err(|error| {
                        io::Error::new(error.kind(), format!("{}: {error}", wav.display()))
                    })?;
                    remaining -= decoded.frames().len();
                    let clip = Arc::new(decoded);
                    clips.insert(wav, Arc::clone(&clip));
                    clip
                }
            };
            zones.push(Zone {
                note: zone.note,
                velocity_min: zone.velocity_min,
                velocity_max: zone.velocity_max,
                clip,
                playback_loop: zone.playback_loop,
            });
        }
        Self::new(zones)
    }
}

struct Voice {
    note: u8,
    layer: usize,
    step: f64,
    position: f64,
    gain: Ramp,
    released: bool,
    order: u64,
}

struct Slot {
    voice: Option<Voice>,
    last: StereoFrame,
    tail: StereoFrame,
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
    attack: u32,
    release: u32,
    sustain: bool,
    order: u64,
}

impl Sampler {
    pub fn new(bank: Arc<Bank>, rate: u32) -> Option<Self> {
        if !(1..=384_000).contains(&rate) {
            return None;
        }
        Some(Self {
            bank,
            rate: f64::from(rate),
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
        if !(0.0..=1.0).contains(&velocity) {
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
        let residual = slot.fade.value as f32;
        slot.tail = [
            slot.last[0] + slot.tail[0] * residual,
            slot.last[1] + slot.tail[1] * residual,
        ];
        slot.fade = Ramp::new(if slot.tail == [0.0; 2] { 0.0 } else { 1.0 });
        slot.fade.set(0.0, self.release);
        slot.last = [0.0; 2];
        let mut gain = Ramp::new(0.0);
        gain.set(velocity, self.attack);
        slot.voice = Some(Voice {
            note,
            layer: index,
            step: f64::from(layer.clip.sample_rate()) / self.rate,
            position: 0.0,
            gain,
            released: false,
            order: now,
        });
    }

    pub fn note_off(&mut self, note: u8) {
        for voice in self
            .slots
            .iter_mut()
            .filter_map(|slot| slot.voice.as_mut())
            .filter(|voice| voice.note == note)
        {
            voice.released = true;
            if !self.sustain {
                voice.gain.set(0.0, self.release);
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
                voice.gain.set(0.0, self.release);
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
    }

    pub fn render(&mut self, output: &mut [StereoFrame]) {
        output.fill([0.0; 2]);
        for slot in &mut self.slots {
            if slot.fade.value > 0.0 {
                for frame in output.iter_mut().take(self.release as usize) {
                    let gain = slot.fade.tick() as f32;
                    frame[0] += slot.tail[0] * gain;
                    frame[1] += slot.tail[1] * gain;
                    if gain == 0.0 {
                        break;
                    }
                }
            }
            let Some(voice) = &mut slot.voice else {
                continue;
            };
            let layer = &self.bank.keys[usize::from(voice.note)][voice.layer];
            let frames = layer.clip.frames();
            let end = layer
                .playback_loop
                .map_or(frames.len(), |region| region.end);
            let end_fade = (voice.step * f64::from(self.attack)).max(1.0);
            for frame in output.iter_mut() {
                let gain = voice.gain.tick();
                if voice.position >= end as f64 || (gain == 0.0 && voice.gain.target == 0.0) {
                    slot.voice = None;
                    slot.last = [0.0; 2];
                    break;
                }
                let i = voice.position as usize;
                let next = if i + 1 < end {
                    i + 1
                } else {
                    layer.playback_loop.map_or(i, |region| {
                        if region.crossfade_frames == 0 {
                            region.start
                        } else {
                            i
                        }
                    })
                };
                let mut sample =
                    interpolate(frames[i], frames[next], voice.position.fract() as f32);
                let mut level = gain;
                if let Some(region) = layer.playback_loop {
                    let fade_start = (region.end - region.crossfade_frames) as f64;
                    if voice.position >= fade_start && region.crossfade_frames > 0 {
                        let offset = voice.position - fade_start;
                        let j = region.start + offset as usize;
                        let head = interpolate(frames[j], frames[j + 1], offset.fract() as f32);
                        sample = interpolate(
                            sample,
                            head,
                            (offset / region.crossfade_frames as f64) as f32,
                        );
                    }
                    voice.position += voice.step;
                    if voice.position >= end as f64 {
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
                    level *= ((end as f64 - voice.position) / end_fade).min(1.0);
                    voice.position += voice.step;
                }
                slot.last = [sample[0] * level as f32, sample[1] * level as f32];
                frame[0] += slot.last[0];
                frame[1] += slot.last[1];
            }
        }
    }
}

fn interpolate(a: StereoFrame, b: StereoFrame, amount: f32) -> StereoFrame {
    [a[0] + (b[0] - a[0]) * amount, a[1] + (b[1] - a[1]) * amount]
}
