//! Reduced transverse modes of the two non-speaking sections of each key.
//! The lengths describe a nominal scale; the few-cent offsets avoid exact
//! locking to the corresponding partial of the speaking string.

use crate::design::{interp, partial_freq, FrontSupport, KeyParams};
use crate::resonators::{mode, Mode};

pub(crate) fn segments(key: &KeyParams, fs: f64, pitch: f64) -> [Mode; 2] {
    if key.front_support == FrontSupport::Rigid {
        return [Mode::default(); 2];
    }
    let midi = key.midi as f64;
    let front_partial = interp(
        midi,
        &[(72.0, 5.0), (84.0, 4.0), (96.0, 3.0), (108.0, 2.0)],
        false,
    );
    let rear_partial = interp(
        midi,
        &[(50.0, 8.0), (72.0, 6.0), (88.0, 4.0), (108.0, 3.0)],
        false,
    );
    let spread = |salt: usize| ((key.midi * 37 + salt) % 29) as f64 / 29.0 - 0.5;
    let hz = |partial: f64, offset: f64| {
        let target = partial_freq(key.f1, key.b_inh, partial.round() as usize);
        let velocity = 2.0 * key.length * key.f1;
        let length = velocity / (2.0 * target) * 2.0_f64.powf(offset / 1200.0);
        pitch * velocity / (2.0 * length)
    };
    let front_level = if key.front_support == FrontSupport::Capo {
        ((midi - 71.0) / 9.0).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let rear_level = ((midi - 50.0) / 18.0).clamp(0.0, 1.0);
    [
        mode(
            fs,
            hz(front_partial, 26.0 * spread(9)),
            0.15 + 0.055 * key.bridge_pos,
            0.74 * front_level,
        ),
        mode(
            fs,
            hz(rear_partial, 42.0 * spread(21)),
            0.23 + 0.10 * key.bridge_pos,
            0.62 * rear_level,
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design::Unison;

    #[test]
    fn front_and_rear_resonances_have_distinct_key_frequencies() {
        let frequency = |segment: Mode| segment.rotation[1].atan2(segment.rotation[0]);
        let fs = 48_000.0;
        let [front_bass, rear_bass] = segments(&Unison::Acoustic.key_params(36), fs, 1.0);
        assert_eq!(front_bass.drive, 0.0);
        assert_eq!(rear_bass.drive, 0.0);
        let [front, rear] = segments(&Unison::Acoustic.key_params(81), fs, 1.0);
        let [next_front, next_rear] = segments(&Unison::Acoustic.key_params(82), fs, 1.0);
        assert!(front.drive > 0.0 && rear.drive > 0.0);
        assert!((frequency(front) - frequency(rear)).abs() > 0.02);
        assert!(frequency(next_front) > frequency(front));
        assert!(frequency(next_rear) > frequency(rear));
    }
}
