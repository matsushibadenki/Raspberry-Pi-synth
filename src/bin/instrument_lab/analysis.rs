use super::{Metadata, Result, Take, VERSION};
use hound::{SampleFormat, WavReader};
use raspberry_pi_synth::instruments::ModelRevision;
use serde::{Deserialize, Serialize};
use std::{
    f64::consts::TAU,
    io::{Read, Seek},
    ops::Range,
    path::Path,
};

const FLOOR_DBFS: f64 = -90.0;
const DECAY_WINDOWS: usize = 8;
const PITCH_RANGE_CENTS: f64 = 100.0;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Settings {
    attack: Window,
    sustain: Window,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    decay: Option<Window>,
    #[serde(default)]
    channel: Channel,
    #[serde(default = "harmonics")]
    partial_ratios: Vec<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reference_hz: Option<f64>,
    #[serde(default = "yes")]
    measure_pitch: bool,
}

fn harmonics() -> Vec<f64> {
    (1..=8).map(f64::from).collect()
}
fn yes() -> bool {
    true
}

#[derive(Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Channel {
    #[default]
    Mid,
    Left,
    Right,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Window {
    start_ms: f64,
    end_ms: f64,
}

impl Window {
    fn frames(self, rate: u32, len: usize) -> Option<Range<usize>> {
        if !self.start_ms.is_finite()
            || self.start_ms < 0.0
            || !(1.0..=10_000.0).contains(&(self.end_ms - self.start_ms))
        {
            return None;
        }
        let scale = f64::from(rate) / 1000.0;
        let start = (self.start_ms * scale).round() as usize;
        let end = (self.end_ms * scale).round() as usize;
        (start < end && end <= len).then_some(start..end)
    }
}

struct Windows {
    attack: Range<usize>,
    sustain: Range<usize>,
    decay: Option<Range<usize>>,
}

impl Settings {
    fn nominal_pitch(&self, note: u8) -> f64 {
        self.reference_hz
            .unwrap_or_else(|| 440.0 * 2_f64.powf((f64::from(note) - 69.0) / 12.0))
    }

    pub(super) fn validate(&self, rate: u32, len: usize, note: u8) -> Result<()> {
        self.windows(rate, len, note)?;
        Ok(())
    }

    fn windows(&self, rate: u32, len: usize, note: u8) -> Result<Windows> {
        if !(1.0..0.5 * f64::from(rate)).contains(&self.nominal_pitch(note))
            || self.partial_ratios.len() > 32
            || self
                .partial_ratios
                .iter()
                .any(|&ratio| !(0.125..=64.0).contains(&ratio))
            || self
                .partial_ratios
                .windows(2)
                .any(|pair| pair[0] >= pair[1])
        {
            return Err("use a reference frequency below Nyquist and at most 32 ascending partial ratios (0.125–64)".into());
        }
        let frames = |window: Window| {
            window
                .frames(rate, len)
                .ok_or("analysis windows must be 1–10000 ms and inside the WAV")
        };
        Ok(Windows {
            attack: frames(self.attack)?,
            sustain: frames(self.sustain)?,
            decay: self.decay.map(frames).transpose()?,
        })
    }
}

#[derive(Serialize)]
pub(super) struct Report<'a> {
    schema_version: u32,
    wav: &'a Path,
    metadata: &'a Metadata,
    #[serde(skip_serializing_if = "Option::is_none")]
    revision: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    profile: Option<ModelRevision>,
    sample_rate: u32,
    reference_hz: f64,
    pitch_hz: Option<f64>,
    pitch_cents: Option<f64>,
    pitch_periodicity: Option<f64>,
    attack_to_10_ms: Option<f64>,
    attack_10_to_90_ms: Option<f64>,
    partials: Vec<Partial>,
}

#[derive(Serialize)]
struct Partial {
    ratio: f64,
    frequency_hz: f64,
    sustain_dbfs: Option<f64>,
    decay_db_per_s: Option<f64>,
}

#[derive(Serialize)]
pub(super) struct Comparison<'a> {
    schema_version: u32,
    baseline: Report<'a>,
    candidate: Report<'a>,
    candidate_minus_baseline: Difference,
}

#[derive(Serialize)]
struct Difference {
    pitch_cents: Option<f64>,
    attack_to_10_ms: Option<f64>,
    attack_10_to_90_ms: Option<f64>,
    partials: Vec<PartialDifference>,
}

#[derive(Serialize)]
struct PartialDifference {
    ratio: f64,
    sustain_db: Option<f64>,
    decay_db_per_s: Option<f64>,
}

pub(super) fn compare<'a>(baseline: &'a Take, candidate: &'a Take) -> Result<Comparison<'a>> {
    let (a, b) = (&baseline.metadata, &candidate.metadata);
    let (a_settings, b_settings) = (&baseline.analysis, &candidate.analysis);
    if a.instrument != b.instrument
        || a.sounding_note != b.sounding_note
        || a.articulation != b.articulation
        || a.dynamics != b.dynamics
        || a.string_or_fingering != b.string_or_fingering
        || a_settings.partial_ratios != b_settings.partial_ratios
        || a_settings.nominal_pitch(a.sounding_note) != b_settings.nominal_pitch(b.sounding_note)
        || a_settings.measure_pitch != b_settings.measure_pitch
    {
        return Err("comparison requires matching instrument, note, articulation, dynamics, fingering and pitch/partial settings".into());
    }
    let baseline = measure(baseline)?;
    let candidate = measure(candidate)?;
    let delta = |a: Option<f64>, b: Option<f64>| a.zip(b).map(|(a, b)| b - a);
    let candidate_minus_baseline = Difference {
        pitch_cents: delta(baseline.pitch_cents, candidate.pitch_cents),
        attack_to_10_ms: delta(baseline.attack_to_10_ms, candidate.attack_to_10_ms),
        attack_10_to_90_ms: delta(baseline.attack_10_to_90_ms, candidate.attack_10_to_90_ms),
        partials: baseline
            .partials
            .iter()
            .zip(&candidate.partials)
            .map(|(a, b)| PartialDifference {
                ratio: a.ratio,
                sustain_db: delta(a.sustain_dbfs, b.sustain_dbfs),
                decay_db_per_s: delta(a.decay_db_per_s, b.decay_db_per_s),
            })
            .collect(),
    };
    Ok(Comparison {
        schema_version: VERSION,
        baseline,
        candidate,
        candidate_minus_baseline,
    })
}

pub(super) fn measure(take: &Take) -> Result<Report<'_>> {
    let mut reader =
        WavReader::open(&take.wav).map_err(|error| format!("{}: {error}", take.wav.display()))?;
    let spec = reader.spec();
    let rate = spec.sample_rate;
    if !matches!(spec.channels, 1 | 2) || !(8_000..=384_000).contains(&rate) {
        return Err("measurement requires mono or stereo WAV at 8–384 kHz".into());
    }
    let settings = &take.analysis;
    let note = take.metadata.sounding_note;
    let nominal_pitch = settings.nominal_pitch(note);
    let windows = settings.windows(rate, reader.duration() as usize, note)?;
    let (attack_to_10_ms, attack_10_to_90_ms) = attack(
        &read_window(&mut reader, windows.attack, settings.channel)?,
        rate,
    );
    let sustain = read_window(&mut reader, windows.sustain, settings.channel)?;
    let pitch = settings
        .measure_pitch
        .then(|| estimate_pitch(&sustain, rate, nominal_pitch))
        .flatten();
    let fundamental = pitch.map_or(nominal_pitch, |(freq, _)| freq);
    let sustain = Spectrum::new(&sustain);
    let partials: Vec<_> = settings
        .partial_ratios
        .iter()
        .map(|ratio| {
            let frequency_hz = fundamental * ratio;
            Partial {
                ratio: *ratio,
                frequency_hz,
                sustain_dbfs: sustain.level(frequency_hz, rate),
                decay_db_per_s: None,
            }
        })
        .collect();
    let mut report = Report {
        schema_version: VERSION,
        wav: &take.wav,
        metadata: &take.metadata,
        revision: take.rendered.as_ref().map(|r| r.settings.revision.as_str()),
        profile: take.rendered.as_ref().map(|r| r.settings.profile),
        sample_rate: rate,
        reference_hz: nominal_pitch,
        pitch_hz: pitch.map(|(freq, _)| freq),
        pitch_cents: pitch.map(|(freq, _)| 1200.0 * (freq / nominal_pitch).log2()),
        pitch_periodicity: pitch.map(|(_, confidence)| confidence),
        attack_to_10_ms,
        attack_10_to_90_ms,
        partials,
    };
    if let Some(range) = windows.decay {
        let frames = range.len() / DECAY_WINDOWS;
        if frames > 0 {
            let mut levels = vec![[None; DECAY_WINDOWS]; report.partials.len()];
            for index in 0..DECAY_WINDOWS {
                let start = range.start + index * frames;
                let samples = read_window(&mut reader, start..start + frames, settings.channel)?;
                let spectrum = Spectrum::new(&samples);
                for (partial, series) in report.partials.iter().zip(&mut levels) {
                    series[index] = spectrum.level(partial.frequency_hz, rate);
                }
            }
            for (partial, series) in report.partials.iter_mut().zip(&levels) {
                partial.decay_db_per_s = decay_slope(series, frames as f64 / f64::from(rate));
            }
        }
    }
    Ok(report)
}

fn read_window<R: Read + Seek>(
    reader: &mut WavReader<R>,
    range: Range<usize>,
    channel: Channel,
) -> Result<Vec<f64>> {
    let spec = reader.spec();
    reader.seek(range.start.try_into()?)?;
    let decoded = match (spec.sample_format, spec.bits_per_sample) {
        (SampleFormat::Float, 32) => read_channel(
            reader.samples::<f32>().map(|sample| sample.map(f64::from)),
            range.len(),
            spec.channels,
            channel,
        ),
        (SampleFormat::Int, bits @ (8 | 16 | 24 | 32)) => {
            let scale = f64::from(1u32 << (bits - 1));
            read_channel(
                reader
                    .samples::<i32>()
                    .map(|sample| sample.map(|value| f64::from(value) / scale)),
                range.len(),
                spec.channels,
                channel,
            )
        }
        _ => return Err("unsupported analysis WAV encoding".into()),
    }?;
    Ok(decoded)
}

fn read_channel(
    mut values: impl Iterator<Item = hound::Result<f64>>,
    frames: usize,
    channels: u16,
    channel: Channel,
) -> Result<Vec<f64>> {
    let mut mono = Vec::with_capacity(frames);
    let mut next = || -> Result<f64> {
        let value = values.next().ok_or("truncated WAV")??;
        if !value.is_finite() {
            return Err("WAV contains a non-finite sample".into());
        }
        Ok(value)
    };
    for _ in 0..frames {
        let left = next()?;
        let right = if channels == 2 { next()? } else { left };
        mono.push(match channel {
            Channel::Mid => (left + right) * 0.5,
            Channel::Left => left,
            Channel::Right => right,
        });
    }
    Ok(mono)
}

fn attack(samples: &[f64], rate: u32) -> (Option<f64>, Option<f64>) {
    let bin_frames = (f64::from(rate) * 0.001).round() as usize;
    let bins: Vec<_> = samples
        .chunks(bin_frames)
        .map(|part| {
            // Thresholds are applied to RMS amplitude. Keep power here to avoid a square root per bin.
            part.iter().map(|&x| x * x).sum::<f64>() / part.len() as f64
        })
        .collect();
    let peak = bins.iter().copied().fold(0.0, f64::max);
    if peak < 10_f64.powf(FLOOR_DBFS / 10.0) {
        return (None, None);
    }
    let first = |amplitude: f64| {
        bins.iter()
            .position(|&power| power >= peak * amplitude * amplitude)
            .unwrap()
    };
    let ms = 1000.0 * bin_frames as f64 / f64::from(rate);
    let low = first(0.10);
    (Some(low as f64 * ms), Some((first(0.90) - low) as f64 * ms))
}

// Estimate local pitch from normalized autocorrelation near one expected period.
// Averaging bounded groups reduces work on high-rate WAVs while leaving at
// least eight samples per period of the requested pitch.
fn estimate_pitch(samples: &[f64], rate: u32, nominal: f64) -> Option<(f64, f64)> {
    let stride = (f64::from(rate) / (12_000.0_f64).max(nominal * 8.0))
        .floor()
        .max(1.0) as usize;
    let rate = f64::from(rate) / stride as f64;
    let mut averaged: Vec<_> = samples
        .chunks_exact(stride)
        .map(|part| part.iter().sum::<f64>() / stride as f64)
        .collect();
    let period = rate / nominal;
    if averaged.len() as f64 / period < 5.0 || period < 4.0 {
        return None;
    }
    let mean = averaged.iter().sum::<f64>() / averaged.len() as f64;
    for x in &mut averaged {
        *x -= mean;
    }
    let factor = 2_f64.powf(PITCH_RANGE_CENTS / 1200.0);
    let low = (period / factor).floor().max(2.0) as usize - 1;
    let high = (period * factor).ceil() as usize + 1;
    let count = averaged.len().checked_sub(high)?;
    let source = &averaged[..count];
    let energy = source.iter().map(|a| a * a).sum::<f64>();
    if energy / (count as f64) < 10_f64.powf(FLOOR_DBFS / 10.0) {
        return None;
    }
    let score = |lag| {
        let (dot, shifted_energy) = source
            .iter()
            .zip(&averaged[lag..lag + count])
            .fold((0.0, 0.0), |(dot, energy), (a, b)| {
                (dot + a * b, energy + b * b)
            });
        if shifted_energy > 0.0 {
            dot / (energy * shifted_energy).sqrt()
        } else {
            -1.0
        }
    };
    let values: Vec<_> = (low..=high).map(score).collect();
    let (index, &peak) = values
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))?;
    if peak < 0.65 || index == 0 || index == high - low {
        return None;
    }
    let left = values[index - 1];
    let right = values[index + 1];
    let curve = left - 2.0 * peak + right;
    if curve >= 0.0 {
        return None;
    }
    let lag = (low + index) as f64 + 0.5 * (left - right) / curve;
    let found = rate / lag;
    ((1200.0 * (found / nominal).log2()).abs() <= PITCH_RANGE_CENTS)
        .then_some((found, peak.min(1.0)))
}

struct Spectrum {
    windowed: Vec<f64>,
    weight: f64,
}

impl Spectrum {
    fn new(samples: &[f64]) -> Self {
        let angle = TAU / (samples.len() - 1).max(1) as f64;
        let mut weight = 0.0;
        let windowed = samples
            .iter()
            .enumerate()
            .map(|(index, sample)| {
                let window = 0.5 - 0.5 * (angle * index as f64).cos();
                weight += window;
                sample * window
            })
            .collect();
        Self { windowed, weight }
    }

    fn level(&self, frequency: f64, rate: u32) -> Option<f64> {
        let rate = f64::from(rate);
        if frequency >= rate * 0.5 || self.windowed.len() as f64 * frequency / rate < 4.0 {
            return None;
        }
        // Goertzel evaluates the window at the requested frequency rather than an FFT bin.
        let coefficient = 2.0 * (TAU * frequency / rate).cos();
        let (last, previous) = self
            .windowed
            .iter()
            .fold((0.0, 0.0), |(last, previous), sample| {
                (sample + coefficient * last - previous, last)
            });
        let power = last * last + previous * previous - coefficient * last * previous;
        let amplitude = 2.0 * power.max(0.0).sqrt() / self.weight;
        let dbfs = 20.0 * amplitude.log10();
        (dbfs >= FLOOR_DBFS).then_some(dbfs)
    }
}

fn decay_slope(series: &[Option<f64>], step_s: f64) -> Option<f64> {
    let (peak_index, peak) = series
        .iter()
        .enumerate()
        .filter_map(|(i, level)| level.map(|level| (i, level)))
        .max_by(|a, b| a.1.total_cmp(&b.1))?;
    let mut count = 0.0;
    let (mut x, mut y, mut xx, mut xy) = (0.0, 0.0, 0.0, 0.0);
    for level in series[peak_index..]
        .iter()
        .map_while(|p| *p)
        .take_while(|&p| p >= peak - 45.0)
    {
        let time = step_s * count;
        x += time;
        y += level;
        xx += time * time;
        xy += time * level;
        count += 1.0;
    }
    (count >= 3.0).then(|| (xy - x * y / count) / (xx - x * x / count))
}
