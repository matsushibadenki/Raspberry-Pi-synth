//! Streaming WAV front end for the full-band noise suppressor.

use raspberry_pi_synth::{effects::NoiseSuppressor, wav as wav_io};
use std::path::Path;
use wav_io::Result;

const USAGE: &str =
    "usage: denoise INPUT.wav OUTPUT.wav [--reduction-db 0..36] [--profile-ms 1..5000]";
const BLOCK: usize = 512;

fn run() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() == 1 && matches!(args[0].to_str(), Some("--help" | "-h")) {
        println!("{USAGE}");
        return Ok(());
    }
    let [source, destination, options @ ..] = args.as_slice() else {
        return Err(USAGE.into());
    };
    let mut reduction = None;
    let mut profile = None;
    let mut options = options.iter();
    while let Some(option) = options.next() {
        let value = options.next().and_then(|arg| arg.to_str()).ok_or(USAGE)?;
        match option.to_str() {
            Some("--reduction-db") if reduction.is_none() => {
                reduction = Some(value.parse::<f64>()?)
            }
            Some("--profile-ms") if profile.is_none() => {
                let ms = value.parse::<u32>()?;
                if !(1..=5_000).contains(&ms) {
                    return Err("profile duration must be 1–5000 ms".into());
                }
                profile = Some(ms);
            }
            _ => return Err(USAGE.into()),
        }
    }

    let destination = Path::new(destination);
    if destination.try_exists()? {
        return Err("WAV destination already exists".into());
    }
    let mut reader = wav_io::open(source)?;
    let spec = reader.spec();
    let mut denoiser = NoiseSuppressor::new(spec.sample_rate, reduction.unwrap_or(18.0))
        .ok_or("expected a WAV rate of 8–384 kHz and reduction of 0–36 dB")?;
    let mut block = [[0.0; 2]; BLOCK];

    if let Some(ms) = profile {
        let count = (u64::from(ms) * u64::from(spec.sample_rate) / 1_000) as usize;
        if count < denoiser.latency_frames() || u64::from(reader.duration()) < count as u64 {
            return Err(
                "profile must fit in the WAV and include one complete analysis window".into(),
            );
        }
        denoiser.begin_calibration();
        {
            let mut source = wav_io::frames(&mut reader);
            for start in (0..count).step_by(BLOCK) {
                let chunk = &mut block[..(count - start).min(BLOCK)];
                for frame in &mut *chunk {
                    *frame = source.next().ok_or("short noise reference")??;
                }
                denoiser.process_f64(chunk);
            }
        }
        if !denoiser.finish_calibration() {
            return Err(
                "noise reference is silent; use a representative segment or adaptive mode".into(),
            );
        }
        reader.seek(0)?;
    }

    let latency = denoiser.latency_frames();
    let mut skip = latency;
    let mut source = wav_io::frames(&mut reader).chain((0..latency).map(|_| Ok([0.0; 2])));
    wav_io::write(destination, spec, |writer| {
        loop {
            let mut filled = 0;
            for frame in &mut block {
                let Some(sample) = source.next() else { break };
                *frame = sample?;
                filled += 1;
            }
            if filled == 0 {
                break;
            }
            denoiser.process_f64(&mut block[..filled]);
            let discard = skip.min(filled);
            skip -= discard;
            for &frame in &block[discard..filled] {
                wav_io::write_frame(writer, frame)?;
            }
        }
        Ok(())
    })
}

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("denoise: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}
