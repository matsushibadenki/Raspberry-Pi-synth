//! Per-key loudness levelling: a lookup table in front of the engine.
//!
//! The upstream table scales hammer velocity against a bass reference.
//! The acoustic scale has its own calibration relative to the neighbouring
//! notes. Rebuild it with the offline example in `examples/regulate.rs`.

use crate::design::{hammer_velocity, Unison, MIDI_LO, NKEYS};

static REFERENCE: &[u8] = include_bytes!("../data/leveling.bin");
static ACOUSTIC: &[u8] = include_bytes!("../data/acoustic_leveling.bin");

pub struct Leveling {
    /// Key velocities, or log nominal hammer speeds for the acoustic scale.
    levels: Vec<f64>,
    acoustic: bool,
    /// scale[key][level]: hammer velocity multiplier.
    scale: Vec<f64>,
}

impl Leveling {
    /// Load the table measured at the sample rate closest to `fs`.
    pub fn new(fs: f64) -> Leveling {
        Self::for_unison(fs, Unison::Reference)
    }

    pub(crate) fn for_unison(fs: f64, unison: Unison) -> Self {
        let table = match unison {
            Unison::Reference => REFERENCE,
            Unison::Acoustic => ACOUSTIC,
        };
        let bytes = |i: usize| table[4 * i..4 * i + 4].try_into().unwrap();
        let u = |i| u32::from_le_bytes(bytes(i)) as usize;
        let f = |i| f32::from_le_bytes(bytes(i)) as f64;
        let (n_rates, n_levels) = (u(0), u(1));
        let mut levels: Vec<f64> = (0..n_levels).map(|j| f(2 + j)).collect();
        let block = 1 + NKEYS * n_levels;
        let base = 2 + n_levels;
        let mut best: Option<usize> = None;
        for r in 0..n_rates {
            let d = (f(base + r * block) / fs).ln().abs();
            if best.map(|b| d < (f(base + b * block) / fs).ln().abs()).unwrap_or(true) {
                best = Some(r);
            }
        }
        let scale = match best {
            Some(r) => (0..NKEYS * n_levels).map(|i| f(base + r * block + 1 + i)).collect(),
            None => vec![1.0; NKEYS * n_levels],
        };
        let acoustic = matches!(unison, Unison::Acoustic);
        if acoustic {
            // Interpolate log scale against log nominal speed. Their sum
            // is the log impact speed, so ordered knots stay ordered even
            // through steep changes of compensation in the highest octave.
            for value in &mut levels {
                *value = hammer_velocity(*value).ln();
            }
        }
        Leveling { levels, scale, acoustic }
    }

    /// The table's entry for `midi` at its `j`-th key velocity.
    pub fn entry(&self, midi: usize, j: usize) -> f64 {
        self.scale[(midi - MIDI_LO) * self.levels.len() + j]
    }

    /// Hammer velocity multiplier for `midi` struck with key velocity `vel` (0..1).
    pub fn scale(&self, midi: usize, vel: f64) -> f64 {
        let vel = if self.acoustic { hammer_velocity(vel).ln() } else { vel };
        let n = self.levels.len();
        if n == 0 || !(MIDI_LO..MIDI_LO + NKEYS).contains(&midi) {
            return 1.0;
        }
        let row = &self.scale[(midi - MIDI_LO) * n..(midi - MIDI_LO + 1) * n];
        if vel <= self.levels[0] {
            return row[0];
        }
        for j in 1..n {
            if vel <= self.levels[j] {
                let t = (vel - self.levels[j - 1]) / (self.levels[j] - self.levels[j - 1]);
                // interpolate the scale in decibels
                return row[j - 1] * (row[j] / row[j - 1]).powf(t);
            }
        }
        row[n - 1]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn increasing_touch_always_increases_acoustic_hammer_speed() {
        for fs in [44_100.0, 48_000.0, 88_200.0, 96_000.0] {
            let table = Leveling::for_unison(fs, Unison::Acoustic);
            for note in MIDI_LO..MIDI_LO + NKEYS {
                let mut last = 0.0;
                for step in 0..=1024 {
                    let touch = step as f64 / 1024.0;
                    let speed = hammer_velocity(touch) * table.scale(note, touch);
                    assert!(speed > last && speed < crate::engine::MAX_HAMMER_V,
                        "note {note} at {fs} Hz, touch {touch}: {last} -> {speed}");
                    last = speed;
                }
            }
        }
    }
}
