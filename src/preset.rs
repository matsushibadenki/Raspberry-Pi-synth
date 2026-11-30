//! Versioned JSON presets shared by file-based tools and the audio application.

use std::fs::File;
use std::io::{self, Read, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::Parameters;

const VERSION: u32 = 1;
const MAX_BYTES: u64 = 16 * 1024;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Preset {
    version: u32,
    parameters: Parameters,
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

/// Validates the schema, version, and every parameter before returning them.
pub fn decode(bytes: &[u8]) -> io::Result<Parameters> {
    let preset: Preset = serde_json::from_slice(bytes)?;
    if preset.version != VERSION || !preset.parameters.is_valid() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unsupported preset version or invalid parameters",
        ));
    }
    Ok(preset.parameters)
}

/// Writes a complete preset to a temporary file and atomically replaces the target.
pub fn save(path: &Path, parameters: Parameters) -> io::Result<()> {
    if !parameters.is_valid() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid preset parameters",
        ));
    }
    let directory = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut temp = tempfile::NamedTempFile::new_in(directory)?;
    serde_json::to_writer_pretty(
        &mut temp,
        &Preset {
            version: VERSION,
            parameters,
        },
    )?;
    temp.write_all(b"\n")?;
    temp.as_file().sync_all()?;
    temp.persist(path)?;
    Ok(())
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
