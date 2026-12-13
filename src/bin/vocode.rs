//! Offline WAV front end for the Vophex vocoder.

use hound::{SampleFormat, WavSpec};
use raspberry_pi_synth::{
    effects::{Vocoder, VocoderSettings},
    preset, wav as wav_io,
};
use std::path::Path;
use wav_io::Result;

const USAGE: &str = "usage: vocode VOICE.wav CARRIER.wav OUTPUT.wav [--settings SETTINGS.json]";

fn run() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() == 1 && matches!(args[0].to_str(), Some("--help" | "-h")) {
        println!("{USAGE}");
        return Ok(());
    }
    let [voice, carrier, output, options @ ..] = args.as_slice() else {
        return Err(USAGE.into());
    };
    let settings = match options {
        [] => VocoderSettings::default(),
        [flag, path] if flag == "--settings" => {
            serde_json::from_slice(&preset::read(Path::new(path))?)?
        }
        _ => return Err(USAGE.into()),
    };
    let output = Path::new(output);
    if output.try_exists()? {
        return Err("WAV destination already exists".into());
    }
    let mut voice = wav_io::open(voice)?;
    let mut carrier = wav_io::open(carrier)?;
    let rate = carrier.spec().sample_rate;
    if voice.spec().sample_rate != rate {
        return Err("voice and carrier WAVs must have the same sample rate".into());
    }
    if carrier.duration() > (u32::MAX - 128) / 8 {
        return Err("carrier exceeds the stereo Float32 WAV size limit".into());
    }
    let mut vocoder = Vocoder::new(rate, settings)
        .ok_or("invalid vocoder settings or sample rate outside 8–384 kHz")?;
    let spec = WavSpec {
        channels: 2,
        sample_rate: rate,
        bits_per_sample: 32,
        sample_format: SampleFormat::Float,
    };
    let mut voice = wav_io::frames(&mut voice);
    wav_io::write(output, spec, |writer| {
        for frame in wav_io::frames(&mut carrier) {
            let [left, right] = voice.next().transpose()?.unwrap_or([0.0; 2]);
            let processed = vocoder.process_frame(0.5 * (left + right), frame?);
            wav_io::write_frame(writer, processed)?;
        }
        Ok(())
    })
}

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("vocode: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}
