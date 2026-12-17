//! Standalone monophonic MIDI-to-CV bridge for calibrated Linux IIO DACs.
use super::midi::{self, InputSelector};
use crate::midi::Message;
use alsa::seq::{Connect, EventType};
use serde::Deserialize;
use std::{
    error::Error,
    fs::{File, OpenOptions},
    io::{self, Seek, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Calibration {
    pitch_raw: PathBuf,
    gate_raw: PathBuf,
    reference_note: u8,
    reference_code: u32,
    codes_per_octave: f64,
    max_code: u32,
    gate_off: u32,
    gate_on: u32,
}

fn write_code(file: &mut File, code: u32) -> io::Result<()> {
    file.rewind()?;
    file.write_all(format!("{code}\n").as_bytes())
}

struct Outputs {
    pitch: File,
    gate: File,
    cal: Calibration,
}
impl Drop for Outputs {
    fn drop(&mut self) {
        let _ = write_code(&mut self.gate, self.cal.gate_off);
    }
}
impl Outputs {
    fn note(&mut self, note: Option<u8>, bend: f64) -> io::Result<()> {
        if let Some(key) = note {
            let semitones = f64::from(key) - f64::from(self.cal.reference_note) + bend;
            let code =
                f64::from(self.cal.reference_code) + semitones * self.cal.codes_per_octave / 12.0;
            write_code(
                &mut self.pitch,
                code.round().clamp(0.0, f64::from(self.cal.max_code)) as u32,
            )?;
            write_code(&mut self.gate, self.cal.gate_on)
        } else {
            write_code(&mut self.gate, self.cal.gate_off)
        }
    }
}

pub fn run(mut source: InputSelector, channel: u8, path: &Path) -> Result<(), Box<dyn Error>> {
    if !(1..=16).contains(&channel) {
        return Err("MIDI channel must be 1–16".into());
    }
    let cal: Calibration = serde_json::from_reader(File::open(path)?)?;
    if cal.reference_note > 127
        || !cal.codes_per_octave.is_finite()
        || cal.codes_per_octave <= 0.0
        || cal.reference_code > cal.max_code
        || cal.gate_off > cal.max_code
        || cal.gate_on > cal.max_code
        || cal.gate_on == cal.gate_off
        || cal.pitch_raw.canonicalize()? == cal.gate_raw.canonicalize()?
    {
        return Err("invalid CV calibration or DAC channels".into());
    }
    let stop = Arc::new(AtomicBool::new(false));
    for signal in [libc::SIGINT, libc::SIGTERM] {
        signal_hook::flag::register(signal, Arc::clone(&stop))?;
    }
    let open = |p: &Path| OpenOptions::new().write(true).open(p);
    let mut output = Outputs {
        pitch: open(&cal.pitch_raw)?,
        gate: open(&cal.gate_raw)?,
        cal,
    };
    output.note(None, 0.0)?;
    while !stop.load(Ordering::Relaxed) {
        let connection = match midi::connect(&mut source) {
            Ok(value) => value,
            Err(error) if matches!(error.errno(), libc::ENOENT | libc::ENODEV | libc::ENXIO) => {
                std::thread::sleep(Duration::from_millis(200));
                continue;
            }
            Err(error) => return Err(error.into()),
        };
        let mut input = connection.seq.input();
        let mut held = Vec::<u8>::with_capacity(128);
        let mut counts = [0u32; 128];
        let mut bend = 0.0;
        while !stop.load(Ordering::Relaxed) {
            let event = match input.event_input() {
                Ok(event) => event,
                Err(error) if error.errno() == libc::EAGAIN => {
                    std::thread::sleep(Duration::from_millis(1));
                    continue;
                }
                Err(error) if error.errno() == libc::EINTR => continue,
                Err(error)
                    if matches!(error.errno(), libc::ENOSPC | libc::ENODEV | libc::EPIPE) =>
                {
                    break;
                }
                Err(error) => return Err(error.into()),
            };
            if event.get_type() == EventType::PortUnsubscribed
                && event.get_data::<Connect>().is_some_and(|c| {
                    c.sender == connection.source && c.dest == connection.destination
                })
            {
                break;
            }
            if event.get_source() != connection.source {
                continue;
            }
            match midi::decode(&event, channel - 1) {
                Some(
                    Message::NoteOff(note)
                    | Message::Midi1NoteOff { note, .. }
                    | Message::NoteOn { note, velocity: 0 },
                ) if note < 128 => {
                    let count = &mut counts[note as usize];
                    if *count == 0 {
                        continue;
                    }
                    *count -= 1;
                    if *count != 0 {
                        continue;
                    }
                    let current = held.last().copied();
                    held.retain(|&key| key != note);
                    if current != Some(note) {
                        continue;
                    }
                }
                Some(Message::NoteOn { note, .. }) if note < 128 => {
                    counts[note as usize] = counts[note as usize].saturating_add(1);
                    held.retain(|&key| key != note);
                    held.push(note);
                }
                Some(Message::PitchBend(value)) => bend = f64::from(value) / 4096.0,
                Some(Message::ControlChange {
                    number: 120 | 123, ..
                }) => {
                    held.clear();
                    counts.fill(0);
                }
                Some(Message::ControlChange { number: 121, .. }) => bend = 0.0,
                _ => continue,
            }
            output.note(held.last().copied(), bend)?;
        }
        output.note(None, 0.0)?;
    }
    Ok(())
}
