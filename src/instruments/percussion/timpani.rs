//! Radial membrane shapes and a short mallet force pulse.
use super::{MODES, NoteModes};
use std::f64::consts::TAU;

const RADIAL_SAMPLES: usize = 65;

// Representative circular membrane patterns. Frequency and damping use
// the air-loaded modal profile, independent of the ideal membrane shapes.
const MODAL_SHAPES: [(u32, f64); MODES] = [
    (0, 2.404_826),
    (1, 3.831_706),
    (2, 5.135_622),
    (3, 6.380_162),
    (4, 7.588_342),
    (5, 8.771_484),
    (6, 9.936_110),
    (2, 8.417_244),
];

pub(super) struct Head {
    shapes: [[f64; MODES]; RADIAL_SAMPLES],
    pub(super) hardness: f64,
    rate: f64,
}

impl Head {
    pub(super) fn new(rate: f64) -> Self {
        let mut shapes: [[f64; MODES]; RADIAL_SAMPLES] = std::array::from_fn(|step| {
            let radius = step as f64 / (RADIAL_SAMPLES - 1) as f64;
            MODAL_SHAPES.map(|(order, root)| {
                if step == RADIAL_SAMPLES - 1 {
                    0.0
                } else {
                    bessel_j(order, root * radius)
                }
            })
        });
        for mode in 0..MODES {
            let peak = shapes
                .iter()
                .map(|shape| shape[mode].abs())
                .fold(0.0, f64::max);
            for shape in &mut shapes {
                shape[mode] /= peak;
            }
        }
        Self {
            shapes,
            hardness: 0.5,
            rate,
        }
    }

    pub(super) fn strike(&self, note: &NoteModes, position: f64, velocity: f64) -> Pulse {
        let index = position * (RADIAL_SAMPLES - 1) as f64;
        let lower = (index as usize).min(RADIAL_SAMPLES - 2);
        let fraction = index - lower as f64;
        let force = std::array::from_fn(|mode| {
            let a = self.shapes[lower][mode];
            let b = self.shapes[lower + 1][mode];
            note.modes[mode].impulse * velocity * (a + fraction * (b - a))
        });
        let seconds = (0.0028 - 0.00215 * self.hardness) * (1.16 - 0.30 * velocity);
        let samples = (seconds * self.rate).round().max(2.0) as u32;
        Pulse::new(force, samples)
    }
}

// J_m(x) for the bounded argument set above. Evaluated only at construction.
fn bessel_j(order: u32, x: f64) -> f64 {
    let half = x * 0.5;
    let mut term = half.powi(order as i32) / (1..=order).map(f64::from).product::<f64>();
    let mut sum = term;
    for k in 1..=24 {
        term *= -half * half / f64::from(k * (order + k));
        sum += term;
    }
    sum
}

pub(super) struct Pulse {
    pub(super) force: [f64; MODES],
    pub(super) remaining: u32,
    cosine: f64,
    sine: f64,
    advance_cos: f64,
    advance_sin: f64,
    normalization: f64,
}

impl Pulse {
    fn new(force: [f64; MODES], samples: u32) -> Self {
        let normalization = f64::from(samples).recip();
        let (advance_sin, advance_cos) = (TAU * normalization).sin_cos();
        Self {
            force,
            remaining: samples,
            cosine: 1.0,
            sine: 0.0,
            advance_cos,
            advance_sin,
            normalization,
        }
    }

    pub(super) fn tick(&mut self) -> f64 {
        // Raised cosine with unit area. Equal impulses at different contact
        // times excite different spectra without changing their total force.
        let weight = (1.0 - self.cosine).max(0.0) * self.normalization;
        (self.cosine, self.sine) = (
            self.cosine * self.advance_cos - self.sine * self.advance_sin,
            self.sine * self.advance_cos + self.cosine * self.advance_sin,
        );
        self.remaining -= 1;
        weight
    }
}
