//! Instrument voicings for the shared bowed-string model.

use super::ModelRevision;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum StringModel {
    #[serde(rename = "strings")]
    Section,
    Violin,
    Viola,
    Cello,
    DoubleBass,
}

pub(super) type BodyProfile = [(f32, f32, f32); 6];

#[derive(Clone, Copy)]
pub(super) struct BowProfile {
    pub(super) bridge_load: f32,
    pub(super) bridge_seconds: f32,
    pub(super) slip_seconds: f32,
    pub(super) grip: f32,
}

#[derive(Clone, Copy)]
pub(super) struct Profile {
    pub(super) low: u32,
    pub(super) high: u32,
    pub(super) body: Option<BodyProfile>,
    pub(super) attack_scale: f32,
    pub(super) pluck_position: f32,
    pub(super) pluck_decay_scale: f32,
    pub(super) bridge_hz: f32,
    pub(super) brightness: f32,
    pub(super) bow_position: f32,
}

impl StringModel {
    pub(super) fn bow_profile(self, revision: ModelRevision) -> Option<BowProfile> {
        // Initial voicings for the bridge reflection and rosin contact.
        let (bridge_load, bridge_seconds, slip_seconds, grip) = match (self, revision) {
            (_, ModelRevision::BuiltinV1) | (Self::Section, _) => return None,
            (Self::Violin, _) => (0.18, 0.000050, 0.00070, 1.15),
            (_, ModelRevision::BuiltinV2) => return None,
            (Self::Viola, _) => (0.17, 0.000066, 0.00082, 1.20),
            (Self::Cello, _) => (0.16, 0.000093, 0.00098, 1.26),
            (Self::DoubleBass, _) => (0.15, 0.000128, 0.00115, 1.31),
        };
        Some(BowProfile {
            bridge_load,
            bridge_seconds,
            slip_seconds,
            grip,
        })
    }

    pub(super) fn profile(self) -> Profile {
        // Mode frequencies, decay times and gains are initial voicings.
        let (
            low,
            high,
            attack_scale,
            pluck_position,
            pluck_decay_scale,
            bridge_hz,
            brightness,
            bow_position,
            body,
        ) = match self {
            Self::Section => (0, 127, 1.0, 0.17, 1.0, 2550.0, 0.45, 0.75, None),
            Self::Violin => (
                55,
                100,
                0.86,
                0.14,
                0.78,
                2800.0,
                0.59,
                0.80,
                Some([
                    (275.0, 0.060, 0.47),
                    (462.0, 0.050, 0.50),
                    (550.0, 0.041, 0.39),
                    (1020.0, 0.026, 0.27),
                    (2420.0, 0.015, -0.17),
                    (3020.0, 0.011, 0.42),
                ]),
            ),
            Self::Viola => (
                48,
                93,
                1.00,
                0.18,
                1.00,
                2250.0,
                0.48,
                0.75,
                Some([
                    (220.0, 0.071, 0.46),
                    (352.0, 0.061, 0.50),
                    (474.0, 0.046, 0.43),
                    (785.0, 0.034, 0.26),
                    (1740.0, 0.020, -0.16),
                    (2490.0, 0.014, 0.31),
                ]),
            ),
            Self::Cello => (
                36,
                84,
                1.25,
                0.21,
                1.40,
                1560.0,
                0.42,
                0.69,
                Some([
                    (97.0, 0.110, 0.48),
                    (175.0, 0.094, 0.52),
                    (286.0, 0.074, 0.45),
                    (468.0, 0.048, 0.32),
                    (1060.0, 0.024, -0.14),
                    (1810.0, 0.018, 0.30),
                ]),
            ),
            Self::DoubleBass => (
                28,
                72,
                1.50,
                0.24,
                1.72,
                1050.0,
                0.35,
                0.65,
                Some([
                    (61.0, 0.146, 0.48),
                    (105.0, 0.122, 0.53),
                    (173.0, 0.090, 0.47),
                    (338.0, 0.062, 0.31),
                    (742.0, 0.030, -0.14),
                    (1310.0, 0.021, 0.24),
                ]),
            ),
        };
        Profile {
            low,
            high,
            body,
            attack_scale,
            pluck_position,
            pluck_decay_scale,
            bridge_hz,
            brightness,
            bow_position,
        }
    }
}
