//! Per-voice modulation for the dual-oscillator analog synth.

use super::{PolySynth, Ramp, Voice, WaveTables};
use serde::{Deserialize, Serialize};
use std::{
    f64::consts::{PI, TAU},
    sync::OnceLock,
};

const SEGMENTS: usize = 4096;
const MAX_CUTOFF_ANGLE: f64 = PI * 0.42;
const COEFFICIENT_DOMAIN: f64 = 0.8;
const MODULATION_BAND: f64 = 0.47;
const OSC_B_DETUNE: f64 = 1.004_052;

/// Note-triggered envelope for pitch and cutoff modulation.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct ModulationEnvelope {
    pub attack_ms: f64,
    pub decay_ms: f64,
    pub sustain: f64,
    pub release_ms: f64,
}

impl Default for ModulationEnvelope {
    fn default() -> Self {
        Self {
            attack_ms: 5.0,
            decay_ms: 180.0,
            sustain: 0.0,
            release_ms: 120.0,
        }
    }
}

/// Analog modulation depths. Zero depths preserve the unmodulated sound.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct AnalogModulation {
    pub envelope: ModulationEnvelope,
    pub envelope_pitch_semitones: f64,
    pub envelope_cutoff_octaves: f64,
    pub oscillator_cutoff_octaves: f64,
    /// Peak frequency deviation as a multiple of Osc A's carrier frequency.
    pub cross_fm_depth: f64,
    pub oscillator_b_semitones: f64,
}

impl AnalogModulation {
    pub(super) fn is_valid(self) -> bool {
        (-24.0..=24.0).contains(&self.envelope_pitch_semitones)
            && (-8.0..=8.0).contains(&self.envelope_cutoff_octaves)
            && (-4.0..=4.0).contains(&self.oscillator_cutoff_octaves)
            && (0.0..=2.0).contains(&self.cross_fm_depth)
            && (-24.0..=24.0).contains(&self.oscillator_b_semitones)
            && (0.0..=1.0).contains(&self.envelope.sustain)
            && [
                self.envelope.attack_ms,
                self.envelope.decay_ms,
                self.envelope.release_ms,
            ]
            .iter()
            .all(|time| (0.0..=5_000.0).contains(time))
    }
}

type Curve = [f64; SEGMENTS + 1];

struct Curves {
    angle: Curve,
    coefficient: Curve,
    octave: Curve,
    sine: Curve,
}

static CURVES: OnceLock<Curves> = OnceLock::new();

fn read_curve(curve: &Curve, unit: f64) -> f64 {
    let position = unit * SEGMENTS as f64;
    let index = ((position + 0.5) as usize).clamp(1, SEGMENTS - 1);
    let fraction = position - index as f64;
    let center = curve[index];
    let before = curve[index - 1] - center;
    let after = curve[index + 1] - center;
    center + 0.5 * fraction * (after - before + fraction * (before + after))
}

impl Curves {
    fn new() -> Self {
        let coordinate = |i| i as f64 / SEGMENTS as f64;
        Self {
            angle: std::array::from_fn(|i| {
                let coefficient = COEFFICIENT_DOMAIN * coordinate(i);
                (coefficient / (1.0 - coefficient)).atan()
            }),
            coefficient: std::array::from_fn(|i| {
                let warped = (MAX_CUTOFF_ANGLE * coordinate(i)).tan();
                warped / (1.0 + warped)
            }),
            octave: std::array::from_fn(|i| (24.0 * coordinate(i) - 12.0).exp2()),
            sine: std::array::from_fn(|i| (TAU * coordinate(i)).sin()),
        }
    }

    fn ratio(&self, octaves: f64) -> f64 {
        read_curve(&self.octave, ((octaves + 12.0) / 24.0).clamp(0.0, 1.0))
    }

    fn sine(&self, phase: f64) -> f64 {
        read_curve(&self.sine, phase)
    }

    fn modulated_cutoff(&self, coefficient: f64, octaves: f64, min: f64, max: f64) -> f64 {
        let angle = read_curve(&self.angle, coefficient / COEFFICIENT_DOMAIN);
        let modulated = (angle * self.ratio(octaves)).clamp(min, max);
        read_curve(&self.coefficient, modulated / MAX_CUTOFF_ANGLE)
    }
}

/// Average of the sine modulator over the interval used to advance Osc A.
fn average_sine(curves: &Curves, phase: f64, step: f64) -> f64 {
    let midpoint = phase + 0.5 * step;
    let x = PI * step;
    let x2 = x * x;
    let sinc = 1.0
        - x2 * (1.0 / 6.0
            - x2 * (1.0 / 120.0
                - x2 * (1.0 / 5_040.0 - x2 * (1.0 / 362_880.0 - x2 / 39_916_800.0))));
    curves.sine(midpoint - midpoint.floor()) * sinc
}

pub(super) struct Controls {
    pitch: Ramp,
    cutoff: Ramp,
    oscillator_cutoff: Ramp,
    fm: Ramp,
    tuning: Ramp,
    sustain: Ramp,
    pub(super) attack_frames: u32,
    pub(super) release_frames: u32,
    decay_frames: u32,
    curves: &'static Curves,
    min_angle: f64,
    max_angle: f64,
}

impl Controls {
    pub(super) fn new(rate: f64) -> Self {
        let angle_scale = super::Ladder::angle_scale(rate);
        let mut controls = Self {
            pitch: Ramp::new(0.0),
            cutoff: Ramp::new(0.0),
            oscillator_cutoff: Ramp::new(0.0),
            fm: Ramp::new(0.0),
            tuning: Ramp::new(1.0),
            sustain: Ramp::new(0.0),
            attack_frames: 1,
            decay_frames: 1,
            release_frames: 1,
            curves: CURVES.get_or_init(Curves::new),
            min_angle: 5.0 * angle_scale,
            max_angle: rate * 0.42 * angle_scale,
        };
        controls.set(AnalogModulation::default(), rate, 1);
        controls
    }

    pub(super) fn set(&mut self, parameters: AnalogModulation, rate: f64, frames: u32) {
        self.pitch
            .set(parameters.envelope_pitch_semitones / 12.0, frames);
        self.cutoff.set(parameters.envelope_cutoff_octaves, frames);
        self.oscillator_cutoff
            .set(parameters.oscillator_cutoff_octaves, frames);
        self.fm.set(parameters.cross_fm_depth, frames);
        self.tuning
            .set((parameters.oscillator_b_semitones / 12.0).exp2(), frames);
        self.sustain.set(parameters.envelope.sustain, frames);
        self.attack_frames = PolySynth::frames(rate, parameters.envelope.attack_ms);
        self.decay_frames = PolySynth::frames(rate, parameters.envelope.decay_ms);
        self.release_frames = PolySynth::frames(rate, parameters.envelope.release_ms);
    }

    pub(super) fn advance(&mut self, frames: usize) {
        for ramp in [
            &mut self.pitch,
            &mut self.cutoff,
            &mut self.oscillator_cutoff,
            &mut self.fm,
            &mut self.tuning,
            &mut self.sustain,
        ] {
            ramp.advance(frames);
        }
    }

    pub(super) fn tick(&mut self) -> Frame {
        let pitch = self.pitch.tick();
        let cutoff = self.cutoff.tick();
        let oscillator_cutoff = self.oscillator_cutoff.tick();
        let fm = self.fm.tick();
        let tuning = self.tuning.tick();
        Frame {
            unmodulated: pitch == 0.0
                && cutoff == 0.0
                && oscillator_cutoff == 0.0
                && fm == 0.0
                && tuning == 1.0,
            pitch,
            cutoff,
            oscillator_cutoff,
            fm,
            tuning,
            sustain: self.sustain.tick(),
            decay_frames: self.decay_frames,
            curves: self.curves,
            min_angle: self.min_angle,
            max_angle: self.max_angle,
        }
    }
}

pub(super) struct Frame {
    unmodulated: bool,
    pitch: f64,
    cutoff: f64,
    oscillator_cutoff: f64,
    fm: f64,
    tuning: f64,
    sustain: f64,
    decay_frames: u32,
    curves: &'static Curves,
    min_angle: f64,
    max_angle: f64,
}

impl Frame {
    pub(super) fn oscillate(
        &self,
        voice: &mut Voice,
        tables: &WaveTables,
        step: f64,
        saw_mix: f64,
        filter: f64,
    ) -> (f64, f64) {
        if let Some(envelope) = &mut voice.mod_envelope
            && !envelope.next_level(&mut voice.mod_level, self.sustain, self.decay_frames)
        {
            voice.mod_envelope = None;
        }

        if self.unmodulated {
            let a = tables.oscillator(voice.phase, saw_mix, || {
                tables.saw(voice.phase, voice.saw_table)
            });
            let b = tables.saw(voice.detuned_phase, voice.saw_table);
            voice.phase = advance_forward(voice.phase, step.min(0.499_999));
            voice.detuned_phase =
                advance_forward(voice.detuned_phase, (step * OSC_B_DETUNE).min(0.499_999));
            return (0.55 * a + 0.45 * b, filter);
        }

        let b_step = (step * OSC_B_DETUNE * self.tuning).min(0.499_999);
        let pitch = self.pitch * voice.mod_level;
        let carrier = if pitch == 0.0 {
            step
        } else {
            step * self.curves.ratio(pitch)
        }
        .min(0.499_999);
        let sideband_guard = 4.0 * b_step;
        let deviation = if self.fm == 0.0 {
            0.0
        } else {
            (self.fm * carrier).min((MODULATION_BAND - carrier - sideband_guard).max(0.0))
        };

        let a = tables.oscillator(voice.phase, saw_mix, || {
            if pitch == 0.0 && deviation == 0.0 {
                return tables.saw(voice.phase, voice.saw_table);
            }
            let protection = (16.0 * (pitch.abs() + deviation / carrier)).min(1.0);
            let guard = sideband_guard * (16.0 * deviation / carrier).min(1.0);
            tables.saw_with_budget(
                voice.phase,
                voice.saw_table,
                (MODULATION_BAND - guard) / (carrier + deviation),
                protection,
            )
        });
        let b = if self.tuning <= 1.0 {
            tables.saw(voice.detuned_phase, voice.saw_table)
        } else {
            tables.saw_with_budget(
                voice.detuned_phase,
                voice.saw_table,
                MODULATION_BAND / b_step,
                (16.0 * (self.tuning - 1.0)).min(1.0),
            )
        };

        let mut octaves = self.cutoff * voice.mod_level;
        if self.oscillator_cutoff != 0.0 {
            let bandwidth = ((0.20 - b_step) * 10.0).clamp(0.0, 1.0);
            octaves += self.oscillator_cutoff * bandwidth * self.curves.sine(voice.detuned_phase);
        }
        let cutoff = if octaves == 0.0 {
            filter
        } else {
            self.curves
                .modulated_cutoff(filter, octaves, self.min_angle, self.max_angle)
        };
        let offset = if deviation == 0.0 {
            0.0
        } else {
            deviation * average_sine(self.curves, voice.detuned_phase, b_step)
        };
        let next_a = voice.phase + carrier + offset;
        voice.phase = next_a - next_a.floor();
        let next_b = voice.detuned_phase + b_step;
        voice.detuned_phase = next_b - next_b.floor();
        (0.55 * a + 0.45 * b, cutoff)
    }
}

fn advance_forward(phase: f64, step: f64) -> f64 {
    // The positive step is below half a cycle, so at most one wrap is needed.
    let next = phase + step;
    if next >= 1.0 { next - 1.0 } else { next }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_modulation_matches_general_oscillator_output_and_state() {
        for (rate, note, pitch_ratio) in [(384_000, 69, 1.0), (48_000, 127, 4.0)] {
            let mut fast = PolySynth::new_analog(rate).unwrap();
            let mut general = PolySynth::new_analog(rate).unwrap();
            let note_on = crate::midi::Message::NoteOn {
                note,
                velocity: 100,
            };
            fast.apply_midi(note_on);
            general.apply_midi(note_on);
            let mut controls = Controls::new(f64::from(rate));
            let (tables, first) = (fast.tables, fast.voices[0].voice.as_mut().unwrap());
            let second = general.voices[0].voice.as_mut().unwrap();
            let step = first.step * pitch_ratio;
            for index in 0..10_000 {
                let mut frame = controls.tick();
                let mix = f64::from(index % 16) / 15.0;
                assert!(frame.unmodulated);
                let actual = frame.oscillate(first, tables, step, mix, 0.017);
                frame.unmodulated = false;
                let expected = frame.oscillate(second, tables, step, mix, 0.017);
                assert_eq!(actual, expected);
                assert_eq!(first.phase, second.phase);
                assert_eq!(first.detuned_phase, second.detuned_phase);
                assert_eq!(first.mod_level, second.mod_level);
            }
        }
    }

    #[test]
    fn sine_integral_and_cutoff_curves_match_analytic_references() {
        let curves = CURVES.get_or_init(Curves::new);
        for step in [440.0 / 384_000.0, 0.011, 0.17, 0.49] {
            for phase in [0.0, 0.123_456, 0.25, 0.499_9, 0.999_9] {
                let expected = ((TAU * phase).cos() - (TAU * (phase + step)).cos()) / (TAU * step);
                assert!((average_sine(curves, phase, step) - expected).abs() < 4e-7);
            }
        }
        for rate in [48_000.0, 384_000.0] {
            let controls = Controls::new(rate);
            for frequency in [20.0, 440.0, 7_000.0, 19_900.0] {
                let coefficient = super::super::Ladder::coefficient(rate, frequency);
                for octaves in [-5.13_f64, -1.56, 0.125, 1.42, 8.2] {
                    let expected =
                        super::super::Ladder::coefficient(rate, frequency * octaves.exp2());
                    let actual = curves.modulated_cutoff(
                        coefficient,
                        octaves,
                        controls.min_angle,
                        controls.max_angle,
                    );
                    assert!(
                        (actual - expected).abs() < 1e-6,
                        "{rate}/{frequency}/{octaves}: {actual} vs {expected}"
                    );
                }
            }
        }
    }
}
