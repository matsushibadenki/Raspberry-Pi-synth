//! Versioned JSON presets shared by file-based tools and the audio application.

use std::fs::File;
use std::io::{self, Read, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::{Parameters, audio::MixSettings, effects::DelaySettings};

const VERSION: u32 = 2;
const MAX_BYTES: u64 = 16 * 1024;
const BANK_COUNT: usize = 1 << 14;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OutputParameters {
    pub mix: MixSettings,
    pub delay_enabled: bool,
    pub delay: DelaySettings,
}

impl OutputParameters {
    pub fn is_valid(self) -> bool {
        self.mix.is_valid() && self.delay.is_valid()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Patch {
    pub parameters: Parameters,
    pub output: OutputParameters,
}

/// The 128 MIDI program slots, validated and loaded before playback.
pub struct ProgramBank {
    slots: [Option<Patch>; 128],
}

impl ProgramBank {
    /// Loads `0.json` through `127.json`. Missing slots are left empty.
    pub fn load(directory: &Path) -> io::Result<Self> {
        if !directory.metadata()?.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{} is not a preset directory", directory.display()),
            ));
        }
        Self::load_slots(directory)?.ok_or_else(|| no_numbered_presets(directory))
    }

    fn load_slots(directory: &Path) -> io::Result<Option<Self>> {
        let mut slots = [None; 128];
        for (index, slot) in slots.iter_mut().enumerate() {
            let path = directory.join(format!("{index}.json"));
            let bytes = match read(&path) {
                Ok(bytes) => bytes,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => {
                    return Err(io::Error::new(
                        error.kind(),
                        format!("{}: {error}", path.display()),
                    ));
                }
            };
            *slot = Some(decode_patch(&bytes).map_err(|error| {
                io::Error::new(error.kind(), format!("{}: {error}", path.display()))
            })?);
        }
        Ok(slots.iter().any(Option::is_some).then_some(Self { slots }))
    }

    /// Returns a copy of a populated slot without I/O or allocation.
    pub fn get(&self, program: u8) -> Option<Patch> {
        self.slots.get(usize::from(program)).copied().flatten()
    }
}

/// A MIDI program's combined 14-bit bank number and 7-bit program number.
#[derive(Clone, Copy)]
pub struct ProgramAddress {
    pub bank: u16,
    pub program: u8,
}

/// A sparse collection of banks with constant-time lookup on the audio thread.
pub struct ProgramBanks {
    banks: Box<[Option<Box<ProgramBank>>]>,
}

impl ProgramBanks {
    /// Reads numbered subdirectories (0–16383), with numbered files in the
    /// root still accepted as bank 0.
    pub fn load(directory: &Path) -> io::Result<Self> {
        let entries = directory.read_dir()?;
        let mut banks: Box<[Option<Box<ProgramBank>>]> =
            std::iter::repeat_with(|| None).take(BANK_COUNT).collect();
        banks[0] = ProgramBank::load_slots(directory)?.map(Box::new);
        for entry in entries {
            let entry = entry?;
            if !entry.file_type()?.is_dir() {
                continue;
            }
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if !name.bytes().all(|byte| byte.is_ascii_digit()) {
                continue;
            }
            let index = name
                .parse::<usize>()
                .ok()
                .filter(|&index| index < BANK_COUNT)
                .ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!(
                            "{}: MIDI bank number must be 0–16383",
                            entry.path().display()
                        ),
                    )
                })?;
            if banks[index].is_some() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("bank {index} is defined more than once"),
                ));
            }
            banks[index] = Some(Box::new(ProgramBank::load(&entry.path())?));
        }
        if banks.iter().all(Option::is_none) {
            return Err(no_numbered_presets(directory));
        }
        Ok(Self { banks })
    }

    pub fn get(&self, address: ProgramAddress) -> Option<Patch> {
        self.banks
            .get(usize::from(address.bank))?
            .as_ref()?
            .get(address.program)
    }
}

fn no_numbered_presets(directory: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        format!("{} contains no numbered presets", directory.display()),
    )
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Preset {
    version: u32,
    parameters: Parameters,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    output: Option<OutputParameters>,
}

/// Reads a bounded preset file so control-thread reloads cannot allocate
/// arbitrarily large buffers.
pub fn read(path: &Path) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "preset exceeds 16 KiB",
        ));
    }
    Ok(bytes)
}

/// Reads the synthesis parameters from a legacy or current preset.
pub fn decode(bytes: &[u8]) -> io::Result<Parameters> {
    Ok(decode_patch(bytes)?.parameters)
}

/// Validates a whole preset before exposing it to the audio thread.
pub fn decode_patch(bytes: &[u8]) -> io::Result<Patch> {
    let preset: Preset = serde_json::from_slice(bytes)?;
    let output = match (preset.version, preset.output) {
        (1, None) => OutputParameters::default(),
        (VERSION, Some(output)) => output,
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unsupported preset version or output schema",
            ));
        }
    };
    if !preset.parameters.is_valid() || !output.is_valid() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid preset parameters",
        ));
    }
    Ok(Patch {
        parameters: preset.parameters,
        output,
    })
}

/// Saves synthesis parameters with the default output settings.
pub fn save(path: &Path, parameters: Parameters) -> io::Result<()> {
    save_patch(
        path,
        Patch {
            parameters,
            ..Patch::default()
        },
    )
    .map(drop)
}

/// Atomically replaces a version 2 preset and returns the exact bytes written.
pub fn save_patch(path: &Path, patch: Patch) -> io::Result<Vec<u8>> {
    if !patch.parameters.is_valid() || !patch.output.is_valid() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid preset parameters",
        ));
    }
    let directory = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut encoded = serde_json::to_vec_pretty(&Preset {
        version: VERSION,
        parameters: patch.parameters,
        output: Some(patch.output),
    })?;
    encoded.push(b'\n');
    let mut temp = tempfile::NamedTempFile::new_in(directory)?;
    temp.write_all(&encoded)?;
    temp.as_file().sync_all()?;
    temp.persist(path)?;
    Ok(encoded)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AnalogModulation, FilterMode, FilterSlope, ModulationEnvelope, Waveform};

    #[test]
    fn preset_round_trip_and_atomic_replacement() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("preset.json");
        save(&path, Parameters::default()).unwrap();
        let modified = Parameters {
            waveform: Waveform::Saw,
            filter_mode: FilterMode::BandPass,
            filter_slope: FilterSlope::Db12,
            filter_resonance: 0.81,
            filter_drive_db: 9.0,
            modulation: AnalogModulation {
                envelope: ModulationEnvelope {
                    attack_ms: 8.0,
                    ..Default::default()
                },
                envelope_pitch_semitones: -8.0,
                envelope_cutoff_octaves: 3.0,
                oscillator_cutoff_octaves: 0.3,
                cross_fm_depth: 1.2,
                oscillator_b_semitones: 7.0,
            },
            gain_db: -9.0,
            ..Parameters::default()
        };
        save(&path, modified).unwrap();
        let bytes = read(&path).unwrap();
        assert_eq!(decode(&bytes).unwrap(), modified);
        assert!(
            save(
                &path,
                Parameters {
                    cutoff_hz: f64::NAN,
                    ..modified
                }
            )
            .is_err()
        );
        assert_eq!(read(&path).unwrap(), bytes);
        assert_eq!(directory.path().read_dir().unwrap().count(), 1);
    }

    #[test]
    fn older_preset_files_use_ladder_defaults() {
        let legacy = br#"{
          "version": 1,
          "parameters": {
            "waveform":"saw","cutoff_hz":500,"attack_ms":5,
            "decay_ms":100,"sustain":0.8,"release_ms":5,"gain_db":0
          }
        }"#;
        let patch = decode_patch(legacy).unwrap();
        let defaults = Parameters::default();
        assert_eq!(patch.parameters.filter_mode, FilterMode::LowPass);
        assert_eq!(patch.parameters.modulation, AnalogModulation::default());
        assert_eq!(patch.parameters.filter_slope, FilterSlope::Db24);
        assert_eq!(patch.parameters.filter_resonance, defaults.filter_resonance);
        assert_eq!(patch.parameters.filter_drive_db, defaults.filter_drive_db);
    }

    #[test]
    fn corrupt_future_and_out_of_range_presets_are_rejected() {
        assert!(decode(b"{").is_err());
        for (version, cutoff_hz) in [(2, 350.0), (1, -10.0)] {
            let bytes = serde_json::to_vec(&Preset {
                version,
                output: None,
                parameters: Parameters {
                    cutoff_hz,
                    ..Parameters::default()
                },
            })
            .unwrap();
            assert!(decode(&bytes).is_err());
        }
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("oversized.json");
        std::fs::write(&path, vec![0; MAX_BYTES as usize + 1]).unwrap();
        assert!(read(&path).is_err());
    }
}
