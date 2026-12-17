use crate::simd::F4;

#[derive(Clone, Copy, Default)]
pub(crate) struct Mode {
    pub(crate) rotation: [f32; 2],
    pub(crate) drive: f32,
}

pub(crate) fn mode(fs: f64, hz: f64, t60: f64, coupling: f64) -> Mode {
    if hz >= 0.43 * fs || coupling == 0.0 {
        return Mode::default();
    }
    let radius = 10.0_f64.powf(-3.0 / (fs * t60));
    let (sin, cos) = (std::f64::consts::TAU * hz / fs).sin_cos();
    Mode {
        rotation: [(radius * cos) as f32, (radius * sin) as f32],
        drive: (2.0 * (1.0 - radius) * coupling) as f32,
    }
}

/// One damped complex pole per key, packed across four keys.
pub(crate) struct Resonators {
    rotation: [F4; 2],
    state: [F4; 2],
    drive: F4,
}

impl Resonators {
    pub(crate) fn new() -> Self {
        Self {
            rotation: [F4::zero(); 2],
            state: [F4::zero(); 2],
            drive: F4::zero(),
        }
    }

    pub(crate) fn set(&mut self, key: usize, mode: Mode) {
        for (stored, value) in self.rotation.iter_mut().zip(mode.rotation) {
            stored.set(key, value);
        }
        self.drive.set(key, mode.drive);
    }

    #[inline]
    pub(crate) fn step(&mut self, input: F4) -> F4 {
        let [real, imag] = self.state;
        let [cos, sin] = self.rotation;
        self.state = [
            cos * real - sin * imag + self.drive * input,
            sin * real + cos * imag,
        ];
        imag
    }

    pub(crate) fn clear(&mut self, key: usize) {
        for state in &mut self.state {
            state.set(key, 0.0);
        }
    }

    pub(crate) fn ringing(&self, key: usize) -> bool {
        self.state.iter().any(|state| state.get(key).abs() > 2e-5)
    }
}
