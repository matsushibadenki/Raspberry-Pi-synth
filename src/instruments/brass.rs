//! Brass bore and lip parameters, with relative acoustic tube lengths.

use super::winds::WindModel;

// Length increments for lowering the open pitch by 2, 1, and 3 semitones.
pub(super) const VALVE_EXTENSIONS: [f64; 3] = [0.122_462_048, 0.059_463_094, 0.189_207_115];
pub(super) const SLIDE_EXTENSION: f64 = std::f64::consts::SQRT_2 - 1.0;

#[derive(Clone, Copy)]
pub(super) struct Brass {
    pub low: u8,
    pub high: u8,
    pub slide: bool,
    pub tongue_ms: u32,
    pub legato_ms: u32,
    pub lip_ratio: f64,
    pub lip_damping: f32,
    pub lip_mix: f32,
    pub bell_position: f64,
    pub bell_radiation: f64,
}

impl Brass {
    pub fn new(model: WindModel) -> Option<Self> {
        let (
            low,
            high,
            slide,
            tongue_ms,
            legato_ms,
            lip_ratio,
            lip_damping,
            lip_mix,
            bell_position,
            bell_radiation,
        ) = match model {
            WindModel::Trumpet => (54, 84, false, 12, 16, 1.07, 0.65, 0.34, 0.15, 0.35),
            WindModel::Horn => (34, 77, false, 24, 25, 1.03, 0.84, 0.28, 0.20, 0.18),
            WindModel::Trombone => (40, 72, true, 17, 21, 1.05, 0.74, 0.30, 0.18, 0.29),
            WindModel::Tuba => (24, 65, false, 30, 32, 1.02, 0.94, 0.26, 0.24, 0.13),
            _ => return None,
        };
        Some(Self {
            low,
            high,
            slide,
            tongue_ms,
            legato_ms,
            lip_ratio,
            lip_damping,
            lip_mix,
            bell_position,
            bell_radiation,
        })
    }

    pub fn max_length(self) -> f64 {
        1.0 + if self.slide {
            SLIDE_EXTENSION
        } else {
            VALVE_EXTENSIONS.iter().sum()
        }
    }

    pub fn register(self, note: u8) -> f64 {
        f64::from(note.clamp(self.low, self.high) - self.low) / f64::from(self.high - self.low)
    }
}
