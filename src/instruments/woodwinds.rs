//! Articulation, register, and effective tone-hole profiles for concert-pitch MIDI.

use super::WindModel;

#[derive(Clone, Copy)]
pub(super) struct Woodwind {
    pub(super) low: u8,
    pub(super) high: u8,
    registers: [u8; 2],
    span: u8,
    vents: [f32; 12],
    pub(super) tongue_ms: u32,
    pub(super) legato_ms: u32,
    pub(super) reed_bias: f32,
}

pub(super) struct Fingering {
    pub(super) loss: f64,
    pub(super) vent_position: f32,
    pub(super) vent_radiation: f32,
    pub(super) drive: f32,
}

impl Woodwind {
    pub(super) fn new(model: WindModel) -> Option<Self> {
        use WindModel::*;
        // The table maps pitch classes relative to the lowest reed/jet
        // register to an effective tone-hole opening. These are acoustic
        // profiles, not key-by-key fingering charts.
        let (low, high, registers, span, vents, tongue_ms, legato_ms, reed_bias) = match model {
            Flute => (
                60,
                98,
                [72, 86],
                12,
                [
                    0.0, 0.15, 0.18, 0.23, 0.30, 0.38, 0.35, 0.50, 0.47, 0.61, 0.58, 0.70,
                ],
                18,
                12,
                0.0,
            ),
            Clarinet => (
                50,
                94,
                [69, 85],
                19,
                [
                    0.0, 0.14, 0.19, 0.16, 0.29, 0.34, 0.31, 0.40, 0.46, 0.51, 0.48, 0.59,
                ],
                13,
                16,
                0.10,
            ),
            Oboe => (
                58,
                93,
                [72, 82],
                12,
                [
                    0.0, 0.07, 0.13, 0.22, 0.28, 0.24, 0.34, 0.41, 0.39, 0.49, 0.45, 0.57,
                ],
                12,
                14,
                0.22,
            ),
            Bassoon => (
                34,
                76,
                [53, 65],
                12,
                [
                    0.0, 0.06, 0.09, 0.16, 0.11, 0.20, 0.20, 0.27, 0.22, 0.32, 0.29, 0.39,
                ],
                20,
                19,
                0.18,
            ),
            _ => return None,
        };
        Some(Self {
            low,
            high,
            registers,
            span,
            vents,
            tongue_ms,
            legato_ms,
            reed_bias,
        })
    }

    pub(super) fn clarinet_fingering(self, note: u8) -> Fingering {
        let tube_note = match note {
            0..=68 => note,
            69..=84 => note - 19, // A twelfth above its main fingering.
            _ => (note - 24).min(68),
        };
        let mut fingering = self.fingering(tube_note);
        if note >= 69 {
            fingering.loss *= 1.12;
            fingering.vent_radiation += 0.075;
            fingering.drive *= 1.06;
        }
        fingering
    }

    pub(super) fn fingering(self, note: u8) -> Fingering {
        let register =
            usize::from(note >= self.registers[0]) + usize::from(note >= self.registers[1]);
        let relative = note.saturating_sub(self.low);
        let fingering = relative % self.span;
        let vent = self.vents[usize::from(fingering % 12)] + 0.08 * f32::from(fingering / 12);
        let scale = [0.82, 1.10, 1.39][register];
        Fingering {
            loss: f64::from(scale * (0.87 + 0.53 * vent)),
            vent_position: 0.32 + vent * 0.34 + register as f32 * 0.07,
            vent_radiation: vent * [0.20, 0.30, 0.42][register],
            drive: [1.04, 0.97, 0.92][register],
        }
    }
}
