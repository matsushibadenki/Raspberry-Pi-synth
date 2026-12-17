//! Concert voicings of the piano engine. The radiation curves follow
//! relative trends in the Nagoya, Tokyo and Berlin comparison recordings.
//! Hammer and string settings are effective model coefficients.

#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(usize)]
pub enum ConcertGrand {
    F1,
    Cfx,
    ModelD,
    D282,
}

pub(crate) const PICKUP_CROSSOVERS_HZ: [f64; 3] = [180.0, 900.0, 2700.0];

#[derive(Clone, Copy)]
pub(crate) struct StrikeVoicing {
    pub felt: f64,
    pub mass: f64,
    pub bridge: f64,
    pub sustain: f64,
}

impl ConcertGrand {
    pub const ALL: [Self; 4] = [Self::F1, Self::Cfx, Self::ModelD, Self::D282];

    /// Broad spectral balance of the radiated instrument at the microphones.
    /// Linear pressure gains from bass through body, presence and brilliance.
    pub(crate) fn pickup(self) -> [f32; 4] {
        // Relative fit to the Bach takes at A/H, using identical note events
        // for each synthetic profile and matching their overall output levels.
        match self {
            Self::F1 => [1.0; 4],
            Self::Cfx => [1.06, 1.00, 1.00, 0.61],
            Self::ModelD => [1.02, 1.01, 1.00, 1.32],
            Self::D282 => [0.88, 1.09, 0.73, 1.36],
        }
    }

    pub(crate) fn strike(self, note: usize, speed: f64) -> StrikeVoicing {
        let bass = ((60.0 - note as f64) / 24.0).clamp(0.0, 1.0);
        let treble = ((note as f64 - 72.0) / 24.0).clamp(0.0, 1.0);
        let force = (speed / 5.6).clamp(0.0, 1.0);
        match self {
            Self::F1 => StrikeVoicing { felt: 1.0, mass: 1.0, bridge: 1.0, sustain: 1.0 },
            Self::Cfx => StrikeVoicing {
                felt: 1.05 + 0.38 * force + 0.10 * bass,
                mass: 0.93 - 0.05 * treble,
                bridge: 1.07 + 0.10 * bass,
                sustain: 0.94 + 0.08 * treble,
            },
            Self::ModelD => StrikeVoicing {
                felt: 0.84 + 0.30 * force,
                mass: 1.14 - 0.12 * treble,
                bridge: 0.86 + 0.06 * bass,
                sustain: 1.23 + 0.08 * bass,
            },
            Self::D282 => StrikeVoicing {
                felt: 1.00 + 0.32 * force + 0.16 * treble,
                mass: 0.91 + 0.05 * bass,
                bridge: 1.04 + 0.09 * bass - 0.14 * treble,
                sustain: 1.06 - 0.13 * bass + 0.20 * treble,
            },
        }
    }
}
