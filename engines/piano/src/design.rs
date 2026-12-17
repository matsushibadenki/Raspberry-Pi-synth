//! Per-key physical parameters and filter design.
//!
//! The string filters are designed at startup. Live tuning changes the loop
//! delay while retaining those filters.

use crate::{concert::ConcertGrand, string_scale};
use std::f64::consts::PI;

pub const A4_MIN: f64 = 415.0;
pub const A4_DEFAULT: f64 = 440.0;
pub const A4_MAX: f64 = 465.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Temperament {
    Equal,
    JustC,
    PythagoreanC,
}

impl Temperament {
    fn relative_to_equal(self, midi: usize) -> f64 {
        // Chromatic ratios from C. Normalize to the same A in every scale.
        const JUST: [f64; 12] = [
            1.0, 16.0 / 15.0, 9.0 / 8.0, 6.0 / 5.0, 5.0 / 4.0, 4.0 / 3.0,
            45.0 / 32.0, 3.0 / 2.0, 8.0 / 5.0, 5.0 / 3.0, 16.0 / 9.0, 15.0 / 8.0,
        ];
        const PYTHAGOREAN: [f64; 12] = [
            1.0, 2187.0 / 2048.0, 9.0 / 8.0, 32.0 / 27.0, 81.0 / 64.0, 4.0 / 3.0,
            729.0 / 512.0, 3.0 / 2.0, 128.0 / 81.0, 27.0 / 16.0, 16.0 / 9.0, 243.0 / 128.0,
        ];
        let scale = match self {
            Self::Equal => return 1.0,
            Self::JustC => JUST,
            Self::PythagoreanC => PYTHAGOREAN,
        };
        let pitch_class = midi % 12;
        scale[pitch_class] / scale[9] * 2f64.powf((9.0 - pitch_class as f64) / 12.0)
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Tuning {
    pub(crate) a4: f64,
    pub(crate) stretch: f64,
    pub(crate) temperament: Temperament,
}

impl Default for Tuning {
    fn default() -> Self {
        Self { a4: A4_DEFAULT, stretch: 1.0, temperament: Temperament::Equal }
    }
}

impl Tuning {
    /// Frequency multiplier relative to the nominal string design.
    pub(crate) fn ratio(self, midi: usize) -> f64 {
        self.a4 / A4_DEFAULT
            * self.temperament.relative_to_equal(midi)
            * 2f64.powf((self.stretch - 1.0) * stretch_cents(midi) / 1200.0)
    }
}

#[cfg(test)]
mod tuning_tests {
    use super::*;

    fn pitch(tuning: Tuning, midi: usize) -> f64 {
        key_params(midi).f1 * tuning.ratio(midi)
    }

    #[test]
    fn a4_stays_fixed_across_scales_and_stretch_settings() {
        for temperament in [Temperament::Equal, Temperament::JustC, Temperament::PythagoreanC] {
            for stretch in [0.0, 1.0, 2.0] {
                let tuning = Tuning { a4: 442.0, stretch, temperament };
                assert!((pitch(tuning, 69) - 442.0).abs() < 1e-10);
            }
        }
    }

    #[test]
    fn zero_stretch_gives_the_selected_intervals_and_full_stretch_widens_the_scale() {
        for (temperament, major_third) in [
            (Temperament::Equal, 2f64.powf(4.0 / 12.0)),
            (Temperament::JustC, 5.0 / 4.0),
            (Temperament::PythagoreanC, 81.0 / 64.0),
        ] {
            let tuning = Tuning { stretch: 0.0, temperament, ..Tuning::default() };
            let c4 = pitch(tuning, 60);
            assert!((pitch(tuning, 64) / c4 - major_third).abs() < 1e-10);
            assert!((pitch(tuning, 72) / c4 - 2.0).abs() < 1e-10);
            let wide = Tuning { stretch: 2.0, ..tuning };
            assert!(pitch(wide, MIDI_LO) < pitch(tuning, MIDI_LO));
            assert!(pitch(wide, MIDI_LO + NKEYS - 1) > pitch(tuning, MIDI_LO + NKEYS - 1));
        }
    }
}

pub const MIDI_LO: usize = 21;
pub const NKEYS: usize = 88;
pub const MAX_AP: usize = 16;
/// Budget of second-order dispersion sections per string (bass keys).
pub const MAX_BQ: usize = 20;
pub const NZONES: usize = 6;
pub const MAX_STRINGS: usize = 3;
/// Budget of dispersion sections of strings that only ring along (dampers
/// up, not struck): first-order / second-order.
///
/// Such a string is driven by the bridge at the partials of the keys that
/// are played, and answers where its own partials lie close to them. With
/// this budget its partials stay within a few cents of where they belong
/// up to about the 24th to 32nd (the full design of a bass string: up to
/// 10 kHz with up to 20 sections); above that, where the string hardly
/// answers, they do not. How loud and how long the strings ring along is
/// unchanged (on a piece played with the pedal, the third-octave band
/// levels stay within 0.2 dB); which partial of which string answers a
/// given note differs in detail. A struck key always has the full design.
pub const LIGHT_AP: usize = 8;
pub const LIGHT_BQ: usize = 8;
/// First key without a damper (its strings always ring along); past the
/// last key: none.
pub const UNDAMPED_LO: usize = MIDI_LO + NKEYS;

/// Piecewise interpolation over `(x, y)` anchors (linear, or linear in log(y)).
pub fn interp(x: f64, pts: &[(f64, f64)], log: bool) -> f64 {
    if x <= pts[0].0 {
        return pts[0].1;
    }
    for w in pts.windows(2) {
        if x <= w[1].0 {
            let t = (x - w[0].0) / (w[1].0 - w[0].0);
            return if log {
                (w[0].1.ln() + t * (w[1].1.ln() - w[0].1.ln())).exp()
            } else {
                w[0].1 + t * (w[1].1 - w[0].1)
            };
        }
    }
    pts[pts.len() - 1].1
}

/// Deterministic pseudo random number in [0, 1).
pub fn hash01(seed: u32) -> f64 {
    let mut x = seed.wrapping_mul(0x9E37_79B9) ^ 0x85EB_CA6B;
    x ^= x >> 16;
    x = x.wrapping_mul(0x7FEB_352D);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846C_A68B);
    x ^= x >> 16;
    (x as f64) / 4294967296.0
}

/// Where the voicing below ends (C6): from here up both multipliers are 1.
pub const BRILLIANCE_HI: usize = 84;
/// Voicing of the keys below C6 for a more brilliant, longer singing tone:
/// multipliers on the felt stiffness of the hammer and on the frequency
/// dependent loss of the strings (`b3`), over the key number.
///
/// With the values fitted before, partials 7 and up of keys 49..84 were 5
/// to 20 dB weaker shortly after the strike than on the reference
/// recording and died away two to four times faster (C4 at velocity 0.6:
/// partials at 2.4..3.8 kHz at -40..-52 dB, falling by 27..48 dB/s). The
/// soundboard carries that range well; it was missing in the strings. A
/// harder felt puts it into the blow (C4: +8..+13 dB at 2.4..3.8 kHz, up to
/// +18 dB at 5 kHz, contact 2.35 -> 2.15 ms), less loss lets it ring (C4:
/// 16..30 dB/s at 3..4 kHz).
///
/// Above the bass register the felt follows how bright the instrument was
/// before the fit to the recording (2..8 kHz of the first 0.3 s of a note,
/// medians over half octaves): somewhat harder around C4, softer from C5
/// up, where the notes are struck faster since they ring longer and
/// radiate less directly (`direct_share`), which brightens them by itself.
pub const BRILLIANCE_FELT: [(f64, f64); 9] =
    [(21.0, 1.5), (36.0, 2.0), (48.0, 3.0), (54.0, 4.0), (60.0, 3.8), (66.0, 3.0), (72.0, 1.7), (78.0, 1.15), (BRILLIANCE_HI as f64, 1.25)];
pub const BRILLIANCE_LOSS: [(f64, f64); 6] =
    [(21.0, 0.6), (48.0, 0.45), (72.0, 0.45), (BRILLIANCE_HI as f64, 0.68), (96.0, 0.85), (108.0, 1.0)];

/// Highest key of the bass register (C3). Up to here the instrument was
/// judged right by ear as it is: the model of these keys and their entries
/// in the generated tables are left alone (the generators write the
/// entries of the tables in use back for them).
pub const BASS_HI: usize = 48;

/// Share of the direct radiation of the strings (`voicing.rs`) that a key
/// takes: all of it up to `BASS_HI` and from C6 up, `DIRECT_MID` from G3
/// to C5.
///
/// The direct path is a low-passed, nearly mono copy of the bridge wave.
/// At the gains that fill in a weak fundamental it is 6 to 9 dB louder
/// than what the soundboard radiates of the same note, and then the note
/// is mostly that copy: little above its third partial, the same in both
/// microphones (side 5 to 10 dB below mid, where the board alone gives 0).
/// In the middle of the keyboard the instrument without it was judged the
/// more brilliant one; a remainder is kept, so that a note whose
/// fundamental the board carries badly is not left thin. The treble keeps
/// all of it: its notes are little more than their fundamental, and what
/// the board makes of that differs too much from key to key.
pub const DIRECT_MID: f64 = 0.3;
pub fn direct_share(midi: usize) -> f64 {
    interp(midi as f64, &[(BASS_HI as f64, 1.0), (55.0, DIRECT_MID), (72.0, DIRECT_MID), (84.0, 1.0)], false)
}

#[derive(Clone, Debug)]
pub struct KeyParams {
    pub midi: usize,
    pub treble_weight: f64,
    pub(crate) middle_weight: f64,
    /// Extra nearby bridge radiation at the start of a struck note.
    pub attack_pickup: f64,
    /// Pickup of differential motion at the outer pins of a string group.
    pub rocking_pickup: f64,
    /// Share of the linear density carried by the copper wrap in the acoustic scale.
    pub winding_mass_share: f64,
    /// Frequency of the first partial (includes stretch tuning) [Hz].
    pub f1: f64,
    pub(crate) front_support: FrontSupport,
    /// Inharmonicity coefficient B: f_n = n f0 sqrt(1 + B n^2).
    pub b_inh: f64,
    /// Number of waveguides (strings, or string + 2nd polarisation for mono-strung keys).
    pub n_wg: usize,
    /// Number of waveguides struck directly by the hammer.
    pub n_struck: usize,
    /// Per-waveguide detuning [cents].
    pub detune: [f64; MAX_STRINGS],
    /// Per-waveguide bridge coupling weight.
    pub coupling: [f64; MAX_STRINGS],
    /// Per-waveguide hammer stiffness factor (felt irregularity).
    pub strike: [f64; MAX_STRINGS],
    /// Fraction of the hammer force leaking into the non-struck polarisation.
    pub pol_leak: f64,
    /// Characteristic impedance of one string [kg/s].
    pub z: f64,
    pub hammer_mass: f64,
    pub hammer_k: f64,
    pub hammer_p: f64,
    /// Striking point as a fraction of the string length.
    pub strike_ratio: f64,
    /// Felt clearance of each string relative to the first contact [m].
    pub contact_gaps: [f64; MAX_STRINGS],
    /// Decay rate of the in-phase (bridge-coupled) mode [dB/s].
    pub rate_prompt: f64,
    /// Decay rate of the uncoupled modes (internal losses) [dB/s].
    pub rate_after: f64,
    /// Frequency dependent loss coefficient: sigma(f) = b1 + b3 (2 pi f)^2.
    pub b3: f64,
    /// T60 once the damper rests on the strings [s]; 0 = key has no damper.
    pub damper_t60: f64,
    pub(crate) damper_shape: Option<crate::damper::Shape>,
    /// Position along the bridge, 0 (bass) .. 1 (treble).
    pub bridge_pos: f64,
    /// Relative deviation of each waveguide's inharmonicity coefficient
    /// (string irregularities): breaks the regular beat pattern of a unison.
    pub b_var: [f64; MAX_STRINGS],
    /// Speaking length [m].
    pub length: f64,
    /// Longitudinal stiffness E A of the string (core) [N].
    pub ea: f64,
    /// Frequency of the first longitudinal mode [Hz].
    pub f_long: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum FrontSupport {
    Rigid,
    Agraffe,
    Capo,
}

impl FrontSupport {
    /// A broadband reflection with a small compliant, lossy component.
    pub(crate) fn reflection(self, fs: f64, fundamental: f64) -> EndReflection {
        let (mix, cutoff) = match self {
            Self::Rigid => (0.0, 4_000.0),
            Self::Agraffe => (0.014, 2_800.0),
            // The short strings encounter the termination once per cycle.
            // Limit per-pass loss so their fundamentals retain a long tail.
            Self::Capo => (0.0025 * (900.0 / fundamental).clamp(0.22, 1.0), 5_200.0),
        };
        EndReflection { mix, pole: (-2.0 * PI * cutoff / fs).exp() }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct EndReflection {
    pub(crate) mix: f64,
    pub(crate) pole: f64,
}

impl EndReflection {
    pub(crate) fn phase(self, omega: f64) -> f64 {
        let zero = (1.0 - self.mix) * self.pole / (1.0 - self.mix * self.pole);
        loss_phase(self.pole, omega) - loss_phase(zero, omega)
    }
}

/// Nominal wire gauges for this grand scale, in millimetres. Only the
/// steel core bears longitudinal tension; the helical wrap adds mass.
fn apply_acoustic_wire(key: &mut KeyParams, grand: ConcertGrand) {
    let nominal = string_scale::nominal(key.midi, key.length).physics(key.f1, false);
    let nominal_b = key.b_inh * (nominal.inharmonicity / key.b_inh).powf(0.30);
    let physics = if let Some(wire) = string_scale::concert_wire(grand, key.midi) {
        key.length = wire.length;
        let physics = wire.physics(key.f1, true);
        // Retain the fitted termination contribution while shifting dispersion
        // in the direction predicted by the new core, length and tension.
        let bending_ratio = (physics.inharmonicity / nominal.inharmonicity).clamp(0.35, 3.0);
        key.b_inh = nominal_b * bending_ratio.sqrt();
        // Blend the change in flexural loss with the measured decay fit.
        key.b3 *= bending_ratio.powf(0.25);
        physics
    } else {
        key.b_inh = nominal_b;
        nominal
    };
    key.z = physics.impedance;
    key.ea = physics.stiffness;
    key.f_long = physics.longitudinal_hz;
    key.winding_mass_share = physics.copper_share;
    // The copper helix adds mass and flexural loss. The core carries the
    // longitudinal load and supplies the bending stiffness.
    key.b3 *= 1.0 + 0.60 * key.winding_mass_share;
}

/// Register-dependent flexural loss before the winding contribution.
/// Bound the bass boost to leave phase margin for the dispersion fit.
pub(crate) fn acoustic_flexural_loss(midi: usize) -> f64 {
    interp(midi as f64, &[
        (21.0, 1.25), (36.0, 4.40), (46.0, 5.00), (55.0, 3.75),
        (60.0, 1.30), (67.0, 0.27), (74.0, 0.55), (84.0, 0.90),
        (89.0, 1.30), (94.0, 1.00), (108.0, 0.95),
    ], false)
}

/// Per-instrument variation of the multi-string unison.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Unison {
    Reference,
    Acoustic,
}

impl Unison {
    pub(crate) fn first_undamped_note(self) -> usize {
        match self {
            Self::Reference => UNDAMPED_LO,
            Self::Acoustic => 90, // F♯6: the top 19 notes have no dampers.
        }
    }

    #[cfg(test)]
    pub(crate) fn key_params(self, midi: usize) -> KeyParams {
        self.key_params_for(midi, ConcertGrand::F1)
    }

    pub(crate) fn key_params_for(self, midi: usize, grand: ConcertGrand) -> KeyParams {
        let grand = if self == Self::Acoustic { grand } else { ConcertGrand::F1 };
        let mut key = key_params_with_strings(midi, string_scale::struck_strings(grand, midi));
        if midi >= self.first_undamped_note() {
            key.damper_t60 = 0.0;
        }
        if matches!(self, Self::Acoustic) {
            if key.damper_t60 > 0.0 {
                key.damper_shape = Some(crate::damper::Shape::for_note(midi));
                // Fit the seated felt to the early decay of the recorded
                // Steinway C. Low wound strings take longer to come to rest.
                key.damper_t60 *= interp(midi as f64, &[
                    (24.0, 2.35), (33.0, 1.43), (43.0, 1.57), (55.0, 1.29),
                    (62.0, 1.68), (69.0, 1.46), (74.0, 1.91), (78.0, 1.76),
                    (84.0, 2.30),
                ], false);
            }
            apply_acoustic_wire(&mut key, grand);
            key.front_support = if midi < 72 { FrontSupport::Agraffe } else { FrontSupport::Capo };
            let seed = midi as u32 * 32;
            key.hammer_k *= 0.97 + 0.06 * hash01(seed + 1);
            key.strike_ratio *= 0.987 + 0.026 * hash01(seed + 2);
            let loss = 0.98 + 0.04 * hash01(seed + 3);
            key.rate_prompt *= loss;
            key.rate_after *= loss;
            key.treble_weight = interp(midi as f64,
                &[(77.0, 0.0), (84.0, 0.55), (91.0, 1.0), (102.0, 0.95), (108.0, 0.8)], false);
            key.middle_weight = interp(midi as f64,
                &[(41.0, 0.0), (55.0, 1.0), (67.0, 1.0), (78.0, 0.0)], false);
            // Carry the body of the note through the initial bridge transient.
            key.attack_pickup = interp(midi as f64, &[
                (41.0, 0.0), (49.0, 0.24), (55.0, 0.78), (60.0, 0.84),
                (67.0, 0.89), (72.0, 0.62), (79.0, 1.35), (84.0, 1.30),
                (90.0, 2.15), (94.0, 0.60), (97.0, 0.0),
            ], false);
            // A shorter felt contact avoids cancelling the speaking fundamental
            // on very short strings. Keep a range of contact times with velocity.
            let head_relief = interp(midi as f64, &[(77.0, 0.0), (90.0, 0.10), (96.0, 0.12), (101.0, 0.22)], false);
            let head_mass = interp(midi as f64, &[
                (21.0, 1.10), (48.0, 1.18), (72.0, 1.16), (84.0, 1.12), (96.0, 1.08), (108.0, 1.0),
            ], false);
            key.hammer_mass *= (1.0 - head_relief) * head_mass;
            key.hammer_k *= 1.0 + 0.48 * key.winding_mass_share;
            // Fit broadband aftersound and flexural loss separately from
            // prompt transfer. Ease the early loss into the board where
            // the new transition loss takes over in the middle register.
            let prompt_loss = key.rate_prompt - key.rate_after;
            key.rate_after *= interp(midi as f64, &[
                (21.0, 0.90), (36.0, 0.55), (46.0, 0.72), (55.0, 0.58),
                (60.0, 1.25), (64.0, 1.09), (72.0, 0.89), (78.0, 0.96),
                (84.0, 0.73), (89.0, 1.00), (93.0, 0.76), (98.0, 0.66),
                (108.0, 0.75),
            ], false);
            key.rate_prompt = key.rate_after + prompt_loss * interp(midi as f64, &[
                (21.0, 1.0), (38.0, 0.85), (55.0, 0.65), (65.0, 0.63), (73.0, 1.0),
                (91.0, 1.0), (96.0, 0.65), (108.0, 0.80),
            ], false);
            key.b3 *= acoustic_flexural_loss(midi);
        }
        if matches!(self, Self::Acoustic) && key.n_struck > 1 {
            let strings = key.n_struck;
            key.rocking_pickup = interp(midi as f64, &[(33.0, 0.045), (45.0, 0.075),
                (72.0, 0.12), (91.0, 0.27), (108.0, 0.21)], false);
            // Minute differences in string height spread out contact with
            // the felt, especially on a slow strike. Keep the offsets fixed
            // per key so repeated performances stay deterministic.
            let clearance = interp(midi as f64, &[(33.0, 24e-6), (60.0, 30e-6), (78.0, 24e-6), (96.0, 10e-6), (108.0, 8e-6)], false);
            for i in 1..strings {
                let variation = 0.85 + 0.30 * hash01(midi as u32 * 16 + i as u32);
                key.contact_gaps[i] = clearance * variation * i as f64 / (strings - 1) as f64;
            }
            let detune = &mut key.detune[..strings];
            let center = detune.iter().sum::<f64>() / strings as f64;
            // Voice the outer strings by their free-running beat rate. The bridge
            // can partly lock the fundamental, while higher partials still beat.
            // Limit the width in cents on the long wound bichords.
            let beat_hz = interp(midi as f64, &[(33.0, 0.20), (45.0, 0.36),
                (60.0, 0.60), (72.0, 0.82), (84.0, 1.05), (108.0, 1.70)], false)
                * (0.9 + 0.2 * hash01(midi as u32 * 16 + 7));
            let span = detune.iter().copied().fold(f64::NEG_INFINITY, f64::max)
                - detune.iter().copied().fold(f64::INFINITY, f64::min);
            let spread = (1200.0 * (beat_hz / key.f1).ln_1p() / std::f64::consts::LN_2)
                .min(5.5) / span;
            for cents in detune {
                *cents = center + (*cents - center) * spread;
            }

            // A small imbalance in bridge leverage lets the string modes
            // exchange energy unevenly. Preserve the total bridge load.
            let weights = &mut key.coupling[..strings];
            for (i, weight) in weights.iter_mut().enumerate() {
                *weight *= 0.96 + 0.08 * hash01(midi as u32 * 16 + 8 + i as u32);
            }
            let normalization = (strings as f64 / weights.iter().map(|w| w * w).sum::<f64>()).sqrt();
            for weight in weights {
                *weight *= normalization;
            }
        }
        key
    }
}

fn stretch_cents(m: usize) -> f64 {
    let m = m as f64;
    // Railsback-like stretch (cents): a cubic, plus the deviation from it
    // measured on the reference instrument (flatter bass, sharper treble).
    // Subtract the cubic's value at MIDI 69 to anchor A4 at every strength.
    2.5e-4 * ((m - 66.0).powi(3) - 27.0)
        + interp(m, &[(21.0, -5.0), (48.0, -5.0), (54.0, -2.5), (60.0, 0.0), (69.0, 0.0), (75.0, 2.0), (81.0, 3.0), (90.0, 2.0), (108.0, 0.0)], false)
}

pub fn key_params(midi: usize) -> KeyParams {
    key_params_with_strings(midi, string_scale::struck_strings(ConcertGrand::F1, midi))
}

fn key_params_with_strings(midi: usize, count: usize) -> KeyParams {
    let m = midi as f64;
    let f1 = A4_DEFAULT * 2f64.powf((m - 69.0) / 12.0 + stretch_cents(midi) / 1200.0);

    // Wound bass strings + plain steel strings, fitted to the partials of
    // the reference instrument (1.0e-4 at C2, 2.6e-4 at C4, 1.6e-3 at A5).
    let b_inh = (-8.0 - 0.11 * (m - 21.0)).exp() + (-9.3 + 0.087 * (m - 48.0)).exp();

    let length = interp(m, &[(21.0, 2.0), (36.0, 1.9), (60.0, 0.62), (96.0, 0.09), (108.0, 0.05)], true);
    let tension = interp(m, &[(21.0, 1100.0), (36.0, 850.0), (60.0, 680.0), (96.0, 750.0), (108.0, 750.0)], true);
    let z = tension / (2.0 * length * f1);

    // Mass of the hammer head. Chaigne & Askenfelt model one string of the
    // unison with (head mass / number of strings); `Voice` shares the whole
    // head between the strings it strikes.
    //
    // Above C6 the head gets light quickly, and the felt of E6..D7 is softer
    // than the trend of the keys below. With the heavier, harder hammers of
    // that trend the blow lasts 1.3 to 2 periods of the note: the
    // fundamental is partly cancelled (by 10 dB on single keys, A7 worst)
    // while partials 2..4 come out 10 to 20 dB stronger than on the
    // reference instrument, whose notes above E6 are nearly pure tones. The
    // weak notes then sound like the thump of the blow plus a thin, glassy
    // tone, and the levelling makes that worse by asking for a much faster
    // hammer. (Fitted to the onset spectra of the reference recording, keys
    // 86..98; the keys up to D6 already matched.)
    let hammer_mass =
        interp(m, &[(21.0, 0.0105), (36.0, 0.0100), (60.0, 0.0090), (84.0, 0.0078), (90.0, 0.0052), (96.0, 0.0045), (108.0, 0.0034)], true);
    let hammer_k = interp(
        m,
        &[(21.0, 3.2e7), (36.0, 6.4e7), (48.0, 2.7e8), (60.0, 0.9e9), (72.0, 6.0e9), (84.0, 4.0e10), (90.0, 2.0e10), (98.0, 7.4e10), (108.0, 2.0e12)],
        true,
    );
    // (the fit above, voiced harder below C6)
    let hammer_k = hammer_k * interp(m, &BRILLIANCE_FELT, true);
    let hammer_p = interp(m, &[(21.0, 2.2), (36.0, 2.3), (60.0, 2.5), (96.0, 3.0), (108.0, 3.0)], false);
    let strike_ratio = interp(m, &[(21.0, 0.125), (60.0, 0.12), (84.0, 0.10), (108.0, 0.07)], false);

    // Rate at which the unison loses energy to the board [dB/s]. Above the
    // bass register the notes ring about 1.5 times as long as the values
    // fitted to the reference recording gave (19 at C4, 25 at C5, 40 at
    // C6, 65 at C7, 100 at C8): the longer, singing decay was judged the
    // more beautiful one. (`sustain.rs` evens out what each key makes of it.)
    let rate_prompt = interp(
        m,
        &[(21.0, 4.0), (36.0, 7.0), (48.0, 12.0), (60.0, 12.7), (72.0, 15.2), (84.0, 22.8), (96.0, 35.0), (108.0, 54.0)],
        true,
    );
    let rate_after = 0.28 * rate_prompt;
    let b3 = interp(m, &[(21.0, 4.0e-9), (48.0, 7.0e-9), (72.0, 5.0e-9), (96.0, 2.5e-9), (108.0, 1.5e-9)], true);
    let b3 = b3 * interp(m, &BRILLIANCE_LOSS, true);
    // The F1 reference damps all keys. The acoustic profile leaves the
    // highest notes free to ring.
    let damper_t60 = if midi >= UNDAMPED_LO {
        0.0
    } else {
        interp(m, &[(21.0, 0.85), (48.0, 0.42), (72.0, 0.26), (91.0, 0.19), (108.0, 0.15)], true)
    };

    // Longitudinal properties. Wound strings: only the steel core carries the
    // tension change, the copper winding only adds mass.
    let mu = z / (2.0 * length * f1);
    let core = interp(m, &[(21.0, 0.22), (33.0, 0.35), (44.0, 0.6), (46.0, 1.0)], false);
    let ea = 2.0e11 * mu * core / 7850.0;
    let f_long = 5050.0 * core.sqrt() / (2.0 * length);

    let seed = (midi as u32) * 16;
    // Unison mistuning, chosen relative to the bridge coupling rate: below
    // sigma_c / (2 pi) the string modes lock (double decay, no beats), above
    // it they beat slowly (Weinreich 1977). Real unisons sit around that limit.
    let sigma_c = (rate_prompt - rate_after) / 8.686;
    let df = sigma_c / (2.0 * PI) * (0.25 + 0.6 * hash01(seed + 1));
    let d = 0.5 * 1731.234 * df / f1; // half spread [cents]
    let (n_wg, n_struck, detune, coupling, strike, pol_leak);
    if count == 1 {
        // One wound string: vertical + horizontal polarisation.
        n_wg = 2;
        n_struck = 1;
        detune = [0.0, 0.4 + 0.6 * hash01(seed + 2), 0.0];
        coupling = [1.0, 0.22, 0.0];
        strike = [1.0, 0.0, 0.0];
        pol_leak = 0.14;
    } else if count == 2 {
        n_wg = 2;
        n_struck = 2;
        detune = [-d, d, 0.0];
        coupling = [1.0, 1.0, 0.0];
        strike = [1.0, 0.92 + 0.12 * hash01(seed + 3), 0.0];
        pol_leak = 0.0;
    } else {
        n_wg = 3;
        n_struck = 3;
        detune = [-d, 0.25 * (hash01(seed + 4) - 0.5), d * (0.6 + 0.6 * hash01(seed + 5))];
        coupling = [1.0, 1.0, 1.0];
        strike = [1.0, 0.92 + 0.12 * hash01(seed + 3), 0.94 + 0.12 * hash01(seed + 6)];
        pol_leak = 0.0;
    }

    KeyParams {
        midi,
        treble_weight: 0.0,
        attack_pickup: 0.0,
        middle_weight: 0.0,
        rocking_pickup: 0.0,
        winding_mass_share: 0.0,
        f1,
        front_support: FrontSupport::Rigid,
        b_inh,
        n_wg,
        n_struck,
        detune,
        coupling,
        strike,
        pol_leak,
        z,
        hammer_mass,
        hammer_k,
        hammer_p,
        strike_ratio,
        contact_gaps: [0.0; MAX_STRINGS],
        rate_prompt,
        rate_after,
        b3,
        damper_t60,
        damper_shape: None,
        bridge_pos: (m - 21.0) / 87.0,
        b_var: [0.0, 0.012 + 0.03 * hash01(seed + 7), -0.012 - 0.03 * hash01(seed + 8)],
        length,
        ea,
        f_long,
    }
}

/// Where a key's strings meet the bridge: (zone, fraction towards zone + 1).
/// Zones 0-1 are the ends of the bass bridge, zones 2-5 lie along the long bridge.
pub fn bridge_zone(midi: usize) -> (usize, f64) {
    if midi <= BASS_BRIDGE_HI {
        (0, (midi - MIDI_LO) as f64 / (BASS_BRIDGE_HI - MIDI_LO) as f64)
    } else {
        let t = 3.0 * (midi - BASS_BRIDGE_HI - 1) as f64 / (MIDI_LO + NKEYS - 1 - BASS_BRIDGE_HI - 1) as f64;
        let z = (t.floor() as usize).min(2);
        (2 + z, t - z as f64)
    }
}

/// Highest key on the bass bridge.
pub const BASS_BRIDGE_HI: usize = 46;

/// MIDI-style velocity (0..1) to hammer velocity [m/s].
pub fn hammer_velocity(vel: f64) -> f64 {
    0.1 + 5.5 * vel.clamp(0.0, 1.0).powf(1.6)
}

// ---------------------------------------------------------------------------
// Filter phase helpers (phase *lag* in radians at normalised frequency w).

/// First-order allpass H(z) = (a + z^-1) / (1 + a z^-1).
#[inline]
pub fn ap_phase(a: f64, w: f64) -> f64 {
    w - 2.0 * (a * w.sin()).atan2(1.0 + a * w.cos())
}

/// One-pole lowpass H(z) = g (1 - p) / (1 - p z^-1).
#[inline]
pub fn loss_phase(p: f64, w: f64) -> f64 {
    (p * w.sin()).atan2(1.0 - p * w.cos())
}

/// One-pole loss filter matching the low-frequency expansion of
/// sigma(f) = b1 + b3 (2 pi f)^2 per round trip.
/// Returns (g, p).
pub fn design_loss(fs: f64, f1: f64, b1: f64, b3: f64) -> (f64, f64) {
    let g = (-b1 / f1).exp();
    let q = b3 * fs * fs / f1;
    let p = 4.0 * q / (4.0 * q + 1.0 + (8.0 * q + 1.0).sqrt());
    (g, p.clamp(0.0, 0.95))
}

/// Dispersion (string stiffness) filter: a cascade of `m_ap` identical
/// first-order allpasses and/or second-order allpass sections.
#[derive(Clone, Debug, Default)]
pub struct Dispersion {
    pub m_ap: usize,
    pub a_ap: f64,
    /// Second-order sections as pole (radius, angle).
    pub poles: Vec<(f64, f64)>,
    /// (fc, beta) of the Abel-Smith design, if that is what `poles` holds.
    pub design: Option<(f64, f64)>,
}

impl Dispersion {
    pub fn none() -> Dispersion {
        Dispersion::default()
    }

    /// Phase lag at normalised frequency w.
    pub fn phase(&self, w: f64) -> f64 {
        let mut phi = self.m_ap as f64 * ap_phase(self.a_ap, w);
        for &(rho, th) in &self.poles {
            phi += 2.0 * w
                + 2.0 * (rho * (w - th).sin()).atan2(1.0 - rho * (w - th).cos())
                + 2.0 * (rho * (w + th).sin()).atan2(1.0 - rho * (w + th).cos());
        }
        phi
    }

    /// Relative cost (first-order sections = 1, biquads = 2.5).
    pub fn cost(&self) -> f64 {
        self.m_ap as f64 + 2.5 * self.poles.len() as f64
    }
}

#[derive(Clone, Debug, Default)]
pub struct LoopDesign {
    /// Round-trip delay hammer -> agraffe -> hammer [samples].
    pub nl: usize,
    /// Round-trip delay hammer -> bridge -> hammer (integer part) [samples].
    pub nr: usize,
    /// Fractional delay (tuning) allpass coefficient.
    pub eta: f64,
}

pub fn partial_freq(f1: f64, b: f64, n: usize) -> f64 {
    let f0 = f1 / (1.0 + b).sqrt();
    let nn = n as f64;
    nn * f0 * (1.0 + b * nn * nn).sqrt()
}

/// Solve the tuning for a given dispersion filter. Returns None if the loop
/// is too short to host the filters.
pub fn tune_loop(fs: f64, f1: f64, loss_p: f64, disp: &Dispersion, strike_ratio: f64) -> Option<LoopDesign> {
    tune_supported_loop(fs, f1, loss_p, disp, strike_ratio, FrontSupport::Rigid.reflection(fs, f1))
}

pub(crate) fn tune_supported_loop(fs: f64, f1: f64, loss_p: f64, disp: &Dispersion,
    strike_ratio: f64, front: EndReflection) -> Option<LoopDesign> {
    let w1 = 2.0 * PI * f1 / fs;
    let d1 = (2.0 * PI - disp.phase(w1) - loss_phase(loss_p, w1) - front.phase(w1)) / w1;
    let d_int = (d1 - 0.5).floor();
    if d_int < 2.0 {
        return None;
    }
    let eta = fractional_tuning(d1 - d_int, w1);
    let d_int = d_int as usize;
    let nl = ((strike_ratio * fs / f1).round() as usize).clamp(1, d_int - 1);
    Some(LoopDesign { nl, nr: d_int - nl, eta })
}

pub(crate) fn fractional_tuning(delay: f64, omega: f64) -> f64 {
    let t = (omega * (1.0 - delay) / 2.0).tan();
    t / (omega.sin() - t * omega.cos())
}

/// Partial frequency errors [cents] of a loop design for partials 2..=k.
pub fn partial_errors(fs: f64, f1: f64, b: f64, loss_p: f64, disp: &Dispersion, k: usize) -> Option<Vec<f64>> {
    let front = FrontSupport::Rigid.reflection(fs, f1);
    let fit = DispersionFit::new(fs, f1, b, loss_p, front, k);
    let errors = fit.errors(disp)?;
    Some(errors.map(|(error, _)| error).collect())
}

/// Partials above `FIT_FW` count progressively less in the fit.
pub const FIT_FW: f64 = 3000.0;

pub fn fit_error(fs: f64, f1: f64, b: f64, loss_p: f64, disp: &Dispersion, k: usize) -> f64 {
    let front = FrontSupport::Rigid.reflection(fs, f1);
    DispersionFit::new(fs, f1, b, loss_p, front, k).error(disp)
}

/// Compare the low modes as well as the wider band of a long acoustic string.
/// With many audible modes below FIT_FW, a frequency-only fit can trade away
/// several cents in the first few partials to improve the upper spectrum.
struct DispersionFit {
    fundamental: f64,
    fundamental_lag: f64,
    modes: Vec<(f64, f64, f64)>,
    weight_sum: f64,
}

impl DispersionFit {
    fn new(fs: f64, f1: f64, b: f64, loss_p: f64, front: EndReflection, k: usize) -> Self {
        let omega = |f| 2.0 * PI * f / fs;
        let supported = front.mix > 0.0;
        let lag = |w| loss_phase(loss_p, w) + if supported { front.phase(w) } else { 0.0 };
        let modes: Vec<_> = (2..=k).map(|n| {
            let f = partial_freq(f1, b, n);
            let w = omega(f);
            let low_modes = if supported { 1.0 + 24.0 / (1.0 + (n as f64 / 7.0).powi(4)) } else { 1.0 };
            let weight = low_modes / (1.0 + (f / FIT_FW).powi(4));
            (w, lag(w), weight)
        }).collect();
        let weight_sum = modes.iter().map(|mode| mode.2).sum();
        Self { fundamental: omega(f1), fundamental_lag: lag(omega(f1)), modes, weight_sum }
    }

    fn errors<'a>(&'a self, disp: &'a Dispersion) -> Option<impl Iterator<Item = (f64, f64)> + 'a> {
        let w1 = self.fundamental;
        let delay = (2.0 * PI - disp.phase(w1) - self.fundamental_lag) / w1;
        let integer = (delay - 0.5).floor();
        if integer < 2.0 {
            return None;
        }
        let eta = fractional_tuning(delay - integer, w1);
        Some(self.modes.iter().enumerate().map(move |(i, &(w, lag, weight))| {
            let target = 2.0 * PI * (i + 2) as f64;
            let phase = w * integer + ap_phase(eta, w) + disp.phase(w) + lag;
            (1731.234 * (phase - target) / target, weight)
        }))
    }

    fn error(&self, disp: &Dispersion) -> f64 {
        let Some(errors) = self.errors(disp) else { return f64::INFINITY };
        let sum: f64 = errors.map(|(error, weight)| weight * error * error).sum();
        (sum / self.weight_sum).sqrt()
    }
}

/// Number of partials considered by the fit.
pub fn fit_partials(fs: f64, f1: f64, b: f64) -> usize {
    let fmax = (0.45 * fs).min(12000.0);
    let mut k = 1;
    while k < 60 && partial_freq(f1, b, k + 1) < fmax {
        k += 1;
    }
    k
}

/// Cascades of M identical first-order allpasses (cheap; good for
/// mid/treble): the best one for each `max_ap` in `budgets`.
fn design_first_order(budgets: &[usize], fit: &impl Fn(&Dispersion) -> f64) -> Vec<(Dispersion, f64)> {
    let cands = [1usize, 2, 3, 4, 6, 8, 10, 12, 14, 16];
    let most = budgets.iter().copied().max().unwrap_or(0);
    let mut results = vec![(Dispersion::none(), fit(&Dispersion::none()))];
    for &m in cands.iter().filter(|&&m| m <= most) {
        let mut d = Dispersion { m_ap: m, a_ap: 0.0, poles: vec![], design: None };
        let mut best = (0.0, f64::INFINITY);
        for i in 0..98 {
            d.a_ap = -0.01 * i as f64;
            let e = fit(&d);
            if e < best.1 {
                best = (d.a_ap, e);
            }
        }
        let centre = best.0;
        for i in 0..41 {
            d.a_ap = (centre - 0.01 + 0.0005 * i as f64).min(0.0);
            let e = fit(&d);
            if e < best.1 {
                best = (d.a_ap, e);
            }
        }
        d.a_ap = best.0;
        results.push((d, best.1));
    }
    budgets
        .iter()
        .map(|&max_ap| {
            let within = || results.iter().filter(|r| r.0.m_ap <= max_ap);
            let min_err = within().map(|r| r.1).fold(f64::INFINITY, f64::min);
            let tol = (1.3 * min_err).max(1.0);
            within().find(|r| r.1 <= tol).unwrap().clone()
        })
        .collect()
}

/// Abel & Smith style design: the desired group delay is cut into bands of
/// 2 pi phase each, one pole pair per band. Accurate up to `fc`, constant
/// group delay above.
pub fn design_abel_smith(fs: f64, f1: f64, b: f64, fc: f64, beta: f64) -> Option<Dispersion> {
    let f0 = f1 / (1.0 + b).sqrt();
    // mode number (continuous) and its derivative w.r.t. x = f / f0
    let n_of = |x: f64| ((-1.0 + (1.0 + 4.0 * b * x * x).sqrt()) / (2.0 * b)).sqrt();
    let wc = 2.0 * PI * fc / fs;
    let xc = fc / f0;
    let nc = n_of(xc);
    let tau_c = (fs / f0) * xc / (nc * (1.0 + 4.0 * b * xc * xc).sqrt());
    let n_min = nc - tau_c * wc / (2.0 * PI);
    let n_sec = (n_min + 0.6).ceil().max(1.0);
    let d0 = (2.0 * PI * nc + tau_c * (PI - wc) - 2.0 * PI * n_sec) / PI;
    if d0 < 3.0 || tau_c - d0 <= 0.0 {
        return None;
    }
    let phi = |w: f64| {
        if w <= wc {
            2.0 * PI * n_of(w * fs / (2.0 * PI) / f0) - d0 * w
        } else {
            2.0 * PI * nc - d0 * wc + (tau_c - d0) * (w - wc)
        }
    };
    let solve = |target: f64| {
        let (mut lo, mut hi) = (0.0, PI);
        for _ in 0..60 {
            let mid = 0.5 * (lo + hi);
            if phi(mid) < target {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        0.5 * (lo + hi)
    };
    let mut poles = vec![];
    let n_sec = n_sec as usize;
    let mut prev = 0.0;
    for k in 1..=n_sec {
        let edge = if k == n_sec { PI } else { solve(2.0 * PI * k as f64) };
        let centre = solve(2.0 * PI * (k as f64 - 0.5));
        let delta = 0.5 * (edge - prev);
        let eta = (1.0 - beta * delta.cos()) / (1.0 - beta);
        let rho = eta - (eta * eta - 1.0).sqrt();
        poles.push((rho, centre));
        prev = edge;
    }
    Some(Dispersion { m_ap: 0, a_ap: 0.0, poles, design: Some((fc, beta)) })
}

/// Choose the dispersion filter that best reproduces
/// f_n = n f0 sqrt(1 + B n^2) within the budget (`max_ap` first-order
/// sections, `max_bq` second-order sections).
pub fn design_dispersion(fs: f64, f1: f64, b: f64, loss_p: f64, max_ap: usize, max_bq: usize) -> (Dispersion, f64, usize) {
    let (mut d, k) = design_dispersions(fs, f1, b, loss_p, &[(max_ap, max_bq)]);
    let (disp, err) = d.remove(0);
    (disp, err, k)
}

/// `design_dispersion` for several budgets `(max_ap, max_bq)` at once (the
/// candidates are only evaluated once): (filter, fit error) per budget, and
/// the number of partials considered.
pub fn design_dispersions(fs: f64, f1: f64, b: f64, loss_p: f64, budgets: &[(usize, usize)]) -> (Vec<(Dispersion, f64)>, usize) {
    design_supported_dispersions(fs, f1, b, loss_p, FrontSupport::Rigid.reflection(fs, f1), budgets)
}

pub(crate) fn design_supported_dispersions(fs: f64, f1: f64, b: f64, loss_p: f64,
    front: EndReflection, budgets: &[(usize, usize)]) -> (Vec<(Dispersion, f64)>, usize) {
    let k = fit_partials(fs, f1, b);
    if k < 2 {
        return (budgets.iter().map(|_| (Dispersion::none(), 0.0)).collect(), k);
    }
    let target = DispersionFit::new(fs, f1, b, loss_p, front, k);
    let fit = |d: &Dispersion| target.error(d);
    let aps: Vec<usize> = budgets.iter().map(|b| b.0).collect();
    let mut best = design_first_order(&aps, &fit);
    let wanted: Vec<bool> = budgets.iter().zip(&best).map(|(bud, be)| bud.1 > 0 && be.1 > 1.5).collect();
    if wanted.iter().any(|&w| w) {
        // Largest accurate band that fits the section budget.
        let mut fc = 10000.0f64.min(0.4 * fs);
        while fc > 500.0 {
            for &beta in &[0.75, 0.85, 0.9] {
                if let Some(d) = design_abel_smith(fs, f1, b, fc, beta) {
                    let fits = |i: usize| wanted[i] && d.poles.len() <= budgets[i].1;
                    if (0..budgets.len()).any(fits) {
                        let e = fit(&d);
                        for i in 0..budgets.len() {
                            if fits(i) && e < 0.8 * best[i].1 {
                                best[i] = (d.clone(), e);
                            }
                        }
                    }
                }
            }
            fc *= 0.92;
        }
    }
    (best, k)
}

/// Variant of a key's dispersion filter for a string whose inharmonicity
/// coefficient deviates by the relative amount `var`.
pub fn vary_dispersion(fs: f64, f1: f64, b: f64, base: &Dispersion, var: f64) -> Dispersion {
    if var == 0.0 {
        return base.clone();
    }
    if let Some((fc, beta)) = base.design {
        if let Some(d) = design_abel_smith(fs, f1, b * (1.0 + var), fc, beta) {
            if d.poles.len() == base.poles.len() {
                return d;
            }
        }
        return base.clone();
    }
    // First-order chain: the dispersion scales with the low-frequency delay
    // (1 + |a|) / (1 - |a|) of each section.
    let mut d = base.clone();
    let a = -d.a_ap;
    let k = (1.0 + a) / (1.0 - a) * (1.0 + var);
    d.a_ap = -((k - 1.0) / (k + 1.0)).clamp(0.0, 0.97);
    d
}

#[cfg(test)]
mod unison_tests {
    use super::*;

    #[test]
    fn copper_wrap_adds_mass_without_increasing_core_stiffness() {
        for midi in MIDI_LO..MIDI_LO + NKEYS {
            let key = Unison::Acoustic.key_params(midi);
            let wave_speed = 2.0 * key.length * key.f1;
            let density = key.z / wave_speed;
            let core_density = 7850.0 * key.ea / 2.0e11;
            assert!((1.0 - core_density / density - key.winding_mass_share).abs() < 1e-12);
            assert_eq!(key.winding_mass_share > 0.0, midi < 46);
            assert!((350.0..1500.0).contains(&(key.z * wave_speed)));
        }
        let low = Unison::Acoustic.key_params(21);
        let tenor = Unison::Acoustic.key_params(60);
        let high = Unison::Acoustic.key_params(108);
        assert!(low.winding_mass_share > 0.7);
        assert!(high.ea < tenor.ea && high.b_inh > tenor.b_inh);
    }

    #[test]
    fn acoustic_unison_preserves_string_count_pitch_center_and_bridge_load() {
        for midi in MIDI_LO..MIDI_LO + NKEYS {
            let original = Unison::Reference.key_params(midi);
            let acoustic = Unison::Acoustic.key_params(midi);
            let strings = match midi { 21..=32 => 1, 33..=44 => 2, _ => 3 };
            assert_eq!(acoustic.n_struck, strings);
            assert_eq!(acoustic.n_wg, original.n_wg);
            assert_eq!(acoustic.rocking_pickup > 0.0, strings > 1);
            assert_eq!(acoustic.contact_gaps[0], 0.0);
            assert!(acoustic.contact_gaps[..strings].windows(2).all(|pair| pair[0] < pair[1]));
            assert!(acoustic.contact_gaps[strings..].iter().all(|&gap| gap == 0.0));

            if strings == 1 {
                assert_eq!(acoustic.detune, original.detune);
                assert_eq!(acoustic.coupling, original.coupling);
                continue;
            }

            let center = |key: &KeyParams| key.detune[..strings].iter().sum::<f64>();
            let load = |key: &KeyParams| key.coupling[..strings].iter().map(|w| w * w).sum::<f64>();
            assert!((center(&original) - center(&acoustic)).abs() < 1e-12);
            assert!((load(&original) - load(&acoustic)).abs() < 1e-12);
            let pitches = &acoustic.detune[..strings];
            let highest = pitches.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            let lowest = pitches.iter().copied().fold(f64::INFINITY, f64::min);
            assert!(highest - lowest <= 5.5 + 1e-10);
            let beat_hz = acoustic.f1 * (2f64.powf(highest / 1200.0) - 2f64.powf(lowest / 1200.0));
            assert!((0.15..2.0).contains(&beat_hz), "key {midi}, beat {beat_hz}");
            assert!((acoustic.detune[0] - acoustic.detune[1]).abs()
                > (original.detune[0] - original.detune[1]).abs());
            assert!(acoustic.coupling[..strings].iter().all(|w| (0.92..=1.09).contains(w)));
        }
    }
}
