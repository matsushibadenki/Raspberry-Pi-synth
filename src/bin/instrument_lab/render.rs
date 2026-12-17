use super::{Case, Result};
use raspberry_pi_synth::{
    instruments::{InstrumentKind, ModelRevision, StereoInstrument},
    midi::{ControlValue, Message},
};
use serde::{Deserialize, Serialize};
use std::{
    io::BufWriter,
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Settings {
    pub(super) profile: ModelRevision,
    pub(super) revision: String,
    sample_rate: u32,
    duration_ms: f64,
    events: Vec<Event>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Event {
    at_ms: f64,
    message: Performance,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum Performance {
    NoteOn {
        note: u8,
        velocity: u8,
    },
    NoteOff {
        note: u8,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        velocity: Option<u8>,
    },
    Cc {
        number: u8,
        value: u8,
    },
    PitchBend {
        value: i16,
    },
    PolyPressure {
        note: u8,
        value: u8,
    },
    Midi2NoteOn {
        note: u8,
        velocity: u16,
    },
    Midi2NoteOff {
        note: u8,
        velocity: u16,
    },
    Midi2Cc {
        number: u8,
        value: u32,
    },
    Midi2PitchBend {
        value: u32,
    },
    Midi2PolyPressure {
        note: u8,
        value: u32,
    },
}

impl Performance {
    fn decode(self) -> Result<Message> {
        let message = match self {
            Self::NoteOn { note, velocity } if note < 128 && velocity < 128 => {
                Message::NoteOn { note, velocity }
            }
            Self::NoteOff {
                note,
                velocity: None,
            } if note < 128 => Message::NoteOff(note),
            Self::NoteOff {
                note,
                velocity: Some(velocity),
            } if note < 128 && velocity < 128 => Message::Midi1NoteOff { note, velocity },
            Self::Cc { number, value } if number < 128 && value < 128 => {
                Message::ControlChange { number, value }
            }
            Self::PitchBend { value } if (-8192..=8191).contains(&value) => {
                Message::PitchBend(value)
            }
            Self::PolyPressure { note, value } if note < 128 && value < 128 => {
                Message::PolyPressure {
                    note,
                    value: ControlValue::Midi1(value),
                }
            }
            Self::Midi2NoteOn { note, velocity } if note < 128 && velocity != 0 => {
                Message::Midi2NoteOn { note, velocity }
            }
            Self::Midi2NoteOff { note, velocity } if note < 128 => {
                Message::Midi2NoteOff { note, velocity }
            }
            Self::Midi2Cc { number, value } if number < 128 && !matches!(number, 0 | 32) => {
                Message::Midi2ControlChange { number, value }
            }
            Self::Midi2PitchBend { value } => Message::Midi2PitchBend(value),
            Self::Midi2PolyPressure { note, value } if note < 128 => Message::PolyPressure {
                note,
                value: ControlValue::Midi2(value),
            },
            _ => return Err("invalid MIDI message data".into()),
        };
        Ok(message)
    }
}

pub(super) fn write(case: &Case, destination: &Path) -> Result<PathBuf> {
    let settings = &case.render;
    let rate = settings.sample_rate;
    if settings.revision.trim().is_empty() {
        return Err("render.revision must identify the source revision or model variant".into());
    }
    if !(44_100..=384_000).contains(&rate) || !(1.0..=60_000.0).contains(&settings.duration_ms) {
        return Err("render requires 44.1–384 kHz and a duration of 1–60000 ms".into());
    }
    if settings.events.is_empty() || settings.events.len() > 32_768 {
        return Err("use 1–32768 MIDI events".into());
    }
    let frame_for = |ms: f64| (ms * f64::from(rate) / 1000.0).round() as usize;
    let duration = frame_for(settings.duration_ms);
    case.analysis
        .validate(rate, duration, case.metadata.sounding_note)?;
    let mut previous = 0.0;
    let mut events = Vec::with_capacity(settings.events.len());
    for (index, event) in settings.events.iter().enumerate() {
        if !(previous..settings.duration_ms).contains(&event.at_ms)
            || frame_for(event.at_ms) >= duration
        {
            return Err(
                format!("event {index} must be in timestamp order and inside the render").into(),
            );
        }
        events.push((
            frame_for(event.at_ms),
            event
                .message
                .decode()
                .map_err(|error| format!("event {index}: {error}"))?,
        ));
        previous = event.at_ms;
    }

    let file_name = destination
        .file_name()
        .ok_or("specify a WAV output filename")?;
    let directory = destination
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .canonicalize()?;
    let destination = directory.join(file_name);
    if destination.try_exists()? {
        return Err("WAV destination already exists".into());
    }
    let kind = InstrumentKind::parse(&case.metadata.instrument).ok_or("unknown instrument")?;
    if !matches!(
        kind,
        InstrumentKind::Piano
            | InstrumentKind::PianoCfx
            | InstrumentKind::PianoD274
            | InstrumentKind::PianoD282
            | InstrumentKind::Strings
            | InstrumentKind::SoloString(_)
            | InstrumentKind::Wind(_)
            | InstrumentKind::Percussion(_)
    ) {
        return Err("choose a physical-model instrument".into());
    }
    let mut instrument = StereoInstrument::with_revision(kind, rate, settings.profile)
        .ok_or("could not prepare instrument")?;
    instrument.disable_room();

    let mut temp = tempfile::NamedTempFile::new_in(&directory)?;
    let mut writer = hound::WavWriter::new(
        BufWriter::new(temp.as_file_mut()),
        hound::WavSpec {
            channels: 2,
            sample_rate: rate,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        },
    )?;
    let mut frames = [[0.0; 2]; 512];
    let mut cursor = 0;
    for (target, message) in events
        .into_iter()
        .map(|(frame, msg)| (frame, Some(msg)))
        .chain(std::iter::once((duration, None)))
    {
        while cursor < target {
            let count = (target - cursor).min(frames.len());
            instrument.render(&mut frames[..count]);
            for &sample in frames[..count].iter().flatten() {
                if !sample.is_finite() {
                    return Err(format!("non-finite sample near frame {cursor}").into());
                }
                writer.write_sample(sample)?;
            }
            cursor += count;
        }
        if let Some(message) = message {
            instrument.apply_midi(message);
        }
    }
    writer.finalize()?;
    temp.as_file().sync_all()?;
    temp.persist_noclobber(&destination)?;
    Ok(destination)
}
