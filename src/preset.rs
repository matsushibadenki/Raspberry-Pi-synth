//! Versioned JSON presets shared by file-based tools and the audio application.

use std::fs::File;
use std::io::{self, Read, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::{Parameters, audio::MixSettings, effects::DelaySettings};

const VERSION: u32 = 2;
const MAX_BYTES: u64 = 16 * 1024;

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
    use crate::Waveform;

    #[test]
    fn preset_round_trip_and_atomic_replacement() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("preset.json");
        save(&path, Parameters::default()).unwrap();
        let modified = Parameters {
            waveform: Waveform::Saw,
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
                    cutoff_hz: f32::NAN,
                    ..modified
                }
            )
            .is_err()
        );
        assert_eq!(read(&path).unwrap(), bytes);
        assert_eq!(directory.path().read_dir().unwrap().count(), 1);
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
