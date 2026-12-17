//! Low-order acoustic model of the piano rim and the air beneath the board.
//! Mode frequencies and decay times are voicing estimates for a grand piano.

/// Frequency (Hz), T60 (s), left and right radiation weights. Opposite
/// signs represent antisymmetric modes across the cabinet.
const MODES: [[(f64, f64, f32, f32); 4]; 3] = [
    // Bass: broad rim motion and enclosed air, predominantly in phase.
    [
        (63.0, 0.38, 0.21, 0.17),
        (96.0, 0.32, 0.20, 0.18),
        (141.0, 0.27, 0.15, -0.13),
        (207.0, 0.24, 0.18, 0.12),
    ],
    // Midrange: shorter, asymmetric rim and case-panel modes.
    [
        (291.0, 0.19, -0.12, 0.18),
        (423.0, 0.15, 0.12, 0.17),
        (611.0, 0.12, 0.09, -0.11),
        (832.0, 0.10, 0.10, 0.13),
    ],
    // Treble: lightly radiating, quickly damped local panel modes.
    [
        (1_240.0, 0.082, 0.10, 0.07),
        (1_760.0, 0.066, -0.08, 0.11),
        (2_480.0, 0.051, 0.11, 0.07),
        (3_460.0, 0.040, 0.08, -0.06),
    ],
];

struct Mode {
    rotation: [f32; 2],
    state: [f32; 2],
    drive: f32,
    pickup: [f32; 2],
}

impl Mode {
    fn new(fs: f64, hz: f64, t60: f64, left: f32, right: f32) -> Self {
        let radius = 10.0_f64.powf(-3.0 / (t60 * fs));
        let (sin, cos) = (std::f64::consts::TAU * hz / fs).sin_cos();
        Self {
            rotation: [(radius * cos) as f32, (radius * sin) as f32],
            state: [0.0; 2],
            drive: (2.0 * (1.0 - radius)) as f32,
            pickup: [left, right],
        }
    }

    fn step(&mut self, left: f32, right: f32) -> f32 {
        let [x, y] = self.state;
        let [c, s] = self.rotation;
        let force = self.pickup[0] * left + self.pickup[1] * right;
        self.state = [c * x - s * y + self.drive * force, s * x + c * y];
        self.state[1]
    }
}

pub(crate) struct Cabinet {
    modes: [[Mode; 4]; 3],
}

impl Cabinet {
    pub(crate) fn new(fs: f64) -> Self {
        Self {
            modes: MODES.map(|band| band.map(|(hz, t60, l, r)| Mode::new(fs, hz, t60, l, r))),
        }
    }

    pub(crate) fn step(&mut self, board: [f32; 2], bridge: [f32; 2], gains: [f32; 3]) -> [f32; 2] {
        // Local treble modes also receive a small contribution from the
        // near-bridge radiation, where short strings are better represented.
        let treble = [board[0] + 0.14 * bridge[0], board[1] + 0.14 * bridge[1]];
        let mut output = [0.0; 2];
        for ((modes, [left, right]), gain) in
            self.modes.iter_mut().zip([board, board, treble]).zip(gains)
        {
            for mode in modes {
                let velocity = gain * mode.step(left, right);
                output[0] += mode.pickup[0] * velocity;
                output[1] += mode.pickup[1] * velocity;
            }
        }
        output
    }

    pub(crate) fn reset(&mut self) {
        for mode in self.modes.iter_mut().flatten() {
            mode.state = [0.0; 2];
        }
    }

    pub(crate) fn is_quiet(&self) -> bool {
        self.modes
            .iter()
            .flatten()
            .all(|mode| mode.state.iter().all(|x| x.abs() < 1e-7))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modal_t60_scales_with_sample_rate() {
        for fs in [44_100.0, 48_000.0, 96_000.0] {
            let t60 = 0.32;
            let mut mode = Mode::new(fs, 96.0, t60, 1.0, 1.0);
            mode.state = [1.0, 0.0];
            for _ in 0..(fs * t60).round() as usize {
                mode.step(0.0, 0.0);
            }
            assert!((mode.state[0].hypot(mode.state[1]) - 0.001).abs() < 2e-6);
        }
    }

    #[test]
    fn each_band_responds_most_strongly_to_its_own_modal_frequency() {
        let fs = 48_000.0;
        for (band, frequency) in [96.0, 423.0, 2_480.0].into_iter().enumerate() {
            let levels = std::array::from_fn::<_, 3, _>(|mode_band| {
                let mut cabinet = Cabinet::new(fs);
                let gains = std::array::from_fn(|i| if i == mode_band { 1.0 } else { 0.0 });
                let mut energy = 0.0;
                for frame in 0..24_000 {
                    let input =
                        (std::f64::consts::TAU * frequency * frame as f64 / fs).sin() as f32;
                    let [l, r] = cabinet.step([input; 2], [0.0; 2], gains);
                    if frame >= 12_000 {
                        energy += l * l + r * r;
                    }
                }
                energy
            });
            for (index, level) in levels.into_iter().enumerate() {
                if index != band {
                    assert!(levels[band] > 4.0 * level, "{frequency} Hz: {levels:?}");
                }
            }
        }
    }

    #[test]
    fn cabinet_rings_in_stereo_and_reset_silences_it() {
        let mut cabinet = Cabinet::new(48_000.0);
        assert_eq!(cabinet.step([0.0; 2], [0.0; 2], [1.0; 3]), [0.0; 2]);
        cabinet.step([1.0, 0.0], [0.0; 2], [1.0; 3]);
        let [left, right] = cabinet.step([0.0; 2], [0.0; 2], [1.0; 3]);
        assert!(left > 0.0 && left != right && !cabinet.is_quiet());
        cabinet.reset();
        assert_eq!(cabinet.step([0.0; 2], [0.0; 2], [1.0; 3]), [0.0; 2]);
        assert!(cabinet.is_quiet());
    }
}
