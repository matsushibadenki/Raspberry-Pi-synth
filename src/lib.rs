//! Hardware-independent synthesis for a mono stream of normalized PCM samples.

pub mod audio;
pub mod effects;
pub mod instruments;
mod ramp;

#[cfg(target_os = "linux")]
pub mod hardware;
pub mod midi;
mod poly;
pub mod preset;
pub mod rhythm;
pub mod sampler;
pub mod ump;
pub mod wav;
pub use poly::{
    AnalogModulation, FilterMode, FilterSlope, ModulationEnvelope, Parameters, PolySynth,
    VOICE_COUNT, Waveform,
};
use std::f64::consts::TAU;

const RAMP_SECONDS: f64 = 0.005;
const OUTPUT_GAIN: f64 = 0.25;

/// A single sine voice for one MIDI input stream.
///
/// The caller owns the output buffer and delivers events in playback order.
/// To schedule an event within a block, render the slice before the event,
/// apply the event, then render the remaining slice.
pub struct SineSynth {
    sample_rate: f64,
    active_note: Option<u8>,
    phase: f64,
    phase_step: f64,
    gain: f64,
    target_gain: f64,
    gain_step: f64,
    ramp_frames: u32,
    ramp_remaining: u32,
}

impl SineSynth {
    /// Creates a silent engine. A zero sample rate returns `None`.
    pub fn new(sample_rate: u32) -> Option<Self> {
        if sample_rate == 0 {
            return None;
        }
        let sample_rate = f64::from(sample_rate);
        Some(Self {
            sample_rate,
            active_note: None,
            phase: 0.0,
            phase_step: 0.0,
            gain: 0.0,
            target_gain: 0.0,
            gain_step: 0.0,
            ramp_frames: (sample_rate * RAMP_SECONDS).ceil() as u32,
            ramp_remaining: 0,
        })
    }

    /// Plays a MIDI note. The most recent note takes priority.
    ///
    /// Values outside MIDI's 7-bit range are ignored. Velocity zero releases
    /// the matching note. Notes at or above Nyquist are ignored.
    pub fn note_on(&mut self, note: u8, velocity: u8) {
        if note > 127 || velocity > 127 {
            return;
        }
        if velocity == 0 {
            self.note_off(note);
            return;
        }
        let frequency = 440.0 * 2.0_f64.powf((f64::from(note) - 69.0) / 12.0);
        if frequency >= self.sample_rate / 2.0 {
            return;
        }
        if self.gain == 0.0 {
            self.phase = 0.0;
        }
        self.active_note = Some(note);
        self.phase_step = TAU * frequency / self.sample_rate;
        self.ramp_to(OUTPUT_GAIN * f64::from(velocity) / 127.0);
    }

    /// Releases the current note if it matches the given MIDI note number.
    pub fn note_off(&mut self, note: u8) {
        if self.active_note == Some(note) {
            self.release();
        }
    }

    /// Releases the current voice, for example after MIDI input is interrupted.
    pub fn release(&mut self) {
        if self.active_note.take().is_some() {
            self.ramp_to(0.0);
        }
    }

    /// Fills the output slice without allocating or interacting with hardware.
    pub fn render(&mut self, output: &mut [f32]) {
        for sample in output {
            if self.ramp_remaining > 0 {
                self.gain += self.gain_step;
                self.ramp_remaining -= 1;
                if self.ramp_remaining == 0 {
                    self.gain = self.target_gain;
                }
            }
            if self.gain == 0.0 {
                *sample = 0.0;
                continue;
            }
            *sample = (self.phase.sin() * self.gain) as f32;
            self.phase += self.phase_step;
            if self.phase >= TAU {
                self.phase -= TAU;
            }
        }
    }

    fn ramp_to(&mut self, gain: f64) {
        self.target_gain = gain;
        self.ramp_remaining = self.ramp_frames;
        self.gain_step = (self.target_gain - self.gain) / f64::from(self.ramp_frames);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn midi_note_69_produces_440_hz_at_48_khz() {
        let mut synth = SineSynth::new(48_000).unwrap();
        synth.note_on(69, 127);
        let mut samples = vec![0.0; 48_000];
        synth.render(&mut samples);

        let crossings: Vec<_> = samples
            .windows(2)
            .enumerate()
            .filter_map(|(index, pair)| (pair[0] < 0.0 && pair[1] >= 0.0).then_some(index))
            .collect();
        let elapsed_frames = crossings.last().unwrap() - crossings.first().unwrap();
        let frequency = 48_000.0 * (crossings.len() - 1) as f64 / elapsed_frames as f64;
        assert!((frequency - 440.0).abs() < 0.05, "measured {frequency} Hz");
        assert!(samples.iter().all(|&sample| sample.abs() <= 0.25));
        assert!(samples.iter().any(|&sample| sample > 0.24));
    }

    #[test]
    fn note_off_and_zero_velocity_fade_to_silence() {
        for release in [true, false] {
            let mut synth = SineSynth::new(48_000).unwrap();
            let mut samples = [1.0; 512];
            synth.render(&mut samples);
            assert!(samples.iter().all(|&sample| sample == 0.0));

            synth.note_on(69, 100);
            synth.render(&mut samples);
            if release {
                synth.note_off(69);
            } else {
                synth.note_on(69, 0);
            }
            synth.render(&mut samples);
            assert!(samples[..239].iter().any(|&sample| sample != 0.0));
            assert!(samples[239..].iter().all(|&sample| sample == 0.0));
        }
    }

    #[test]
    fn old_note_off_and_invalid_events_do_not_stop_the_current_note() {
        assert!(SineSynth::new(0).is_none());
        let mut synth = SineSynth::new(48_000).unwrap();
        synth.note_on(69, 127);
        synth.note_on(72, 127);
        synth.note_off(69);
        synth.note_on(128, 127);
        synth.note_on(72, 128);
        let mut samples = [0.0; 512];
        synth.render(&mut samples);
        assert!(samples[240..].iter().any(|&sample| sample != 0.0));
        synth.note_off(72);
        synth.render(&mut samples);
        assert!(samples[239..].iter().all(|&sample| sample == 0.0));
    }
}
