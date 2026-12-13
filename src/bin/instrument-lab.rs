//! Compare physical-model timbre without ALSA or a running synth.
#[path = "instrument_lab/analysis.rs"]
mod analysis;
#[path = "instrument_lab/render.rs"]
mod render;

use raspberry_pi_synth::instruments::ModelRevision;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    error::Error,
    fs::File,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const VERSION: u32 = 1;
const USAGE: &str = "\
Usage: instrument-lab render CASE.json NEW.wav [--profile builtin_v1|builtin_v2|builtin_v3] > take.json
       instrument-lab measure TAKE.json
       instrument-lab compare BASELINE.json CANDIDATE.json";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    schema_version: u32,
    metadata: Metadata,
    analysis: analysis::Settings,
    render: render::Settings,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Take {
    schema_version: u32,
    wav: PathBuf,
    metadata: Metadata,
    analysis: analysis::Settings,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    rendered: Option<RenderProvenance>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RenderProvenance {
    settings: render::Settings,
    crate_version: String,
    seed_policy: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Metadata {
    instrument: String,
    sounding_note: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    string_or_fingering: Option<String>,
    articulation: String,
    dynamics: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    microphone: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    usage_terms: Option<String>,
}

impl Metadata {
    fn validate(&self, recorded: bool) -> Result<()> {
        if self.sounding_note > 127
            || [&self.instrument, &self.articulation, &self.dynamics]
                .iter()
                .any(|text| text.trim().is_empty())
        {
            return Err("use a MIDI sounding_note of 0–127 and nonempty instrument, articulation and dynamics".into());
        }
        if recorded
            && [&self.microphone, &self.usage_terms]
                .into_iter()
                .any(|text| text.as_deref().is_none_or(|value| value.trim().is_empty()))
        {
            return Err("recorded takes require microphone and usage_terms".into());
        }
        Ok(())
    }
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    const LIMIT: u64 = 4 * 1024 * 1024;
    let mut bytes = Vec::new();
    File::open(path)?.take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Err("manifest exceeds 4 MiB".into());
    }
    Ok(serde_json::from_slice(&bytes).map_err(|error| format!("{}: {error}", path.display()))?)
}

fn validate_version(version: u32) -> Result<()> {
    if version != VERSION {
        return Err(format!("unsupported manifest version {version}, expected {VERSION}").into());
    }
    Ok(())
}

fn load_take(path: &Path) -> Result<Take> {
    let mut take: Take = read_json(path)?;
    validate_version(take.schema_version)?;
    take.metadata.validate(take.rendered.is_none())?;
    take.wav = path.parent().unwrap_or(Path::new("")).join(take.wav);
    Ok(take)
}

fn print_json(report: &impl Serialize) -> Result<()> {
    let mut output = io::stdout().lock();
    serde_json::to_writer_pretty(&mut output, report)?;
    writeln!(&mut output)?;
    Ok(())
}

fn run() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    match args.as_slice() {
        [command] if command == "--help" || command == "-h" => {
            println!("{USAGE}");
            Ok(())
        }
        [command, manifest, output, options @ ..] if command == "render" => {
            let mut case: Case = read_json(Path::new(manifest))?;
            match options {
                [] => {}
                [flag, profile] if flag == "--profile" => {
                    case.render.profile = match profile.to_str() {
                        Some("builtin_v1") => ModelRevision::BuiltinV1,
                        Some("builtin_v2") => ModelRevision::BuiltinV2,
                        Some("builtin_v3") => ModelRevision::BuiltinV3,
                        _ => {
                            return Err(
                                "unknown model profile; use builtin_v1, builtin_v2 or builtin_v3"
                                    .into(),
                            );
                        }
                    };
                }
                _ => return Err(USAGE.into()),
            }
            validate_version(case.schema_version)?;
            case.metadata.validate(false)?;
            let wav = render::write(&case, Path::new(output))?;
            print_json(&Take {
                schema_version: VERSION,
                wav,
                metadata: case.metadata,
                analysis: case.analysis,
                rendered: Some(RenderProvenance {
                    settings: case.render,
                    crate_version: env!("CARGO_PKG_VERSION").into(),
                    seed_policy: "deterministic engine defaults".into(),
                }),
            })
        }
        [command, manifest] if command == "measure" => {
            let take = load_take(Path::new(manifest))?;
            print_json(&analysis::measure(&take)?)
        }
        [command, baseline, candidate] if command == "compare" => {
            let baseline = load_take(Path::new(baseline))?;
            let candidate = load_take(Path::new(candidate))?;
            print_json(&analysis::compare(&baseline, &candidate)?)
        }
        _ => Err(USAGE.into()),
    }
}

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("instrument-lab: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}
