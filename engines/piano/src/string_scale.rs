//! Speaking lengths and wire geometry for the concert voicings.
//! Source anchors and estimated regions are documented in the README.

use std::f64::consts::PI;

use crate::concert::ConcertGrand;
use crate::design::interp;

pub(crate) struct Wire {
    pub length: f64,
    core_mm: f64,
    wrap_mm: f64,
}

pub(crate) struct WirePhysics {
    pub impedance: f64,
    pub stiffness: f64,
    pub longitudinal_hz: f64,
    pub inharmonicity: f64,
    pub copper_share: f64,
}

const STEEL_DENSITY: f64 = 7850.0;
const COPPER_DENSITY: f64 = 8960.0;
const STEEL_MODULUS: f64 = 2.0e11;
const WINDING_FILL: f64 = 0.84;

impl Wire {
    pub fn physics(&self, f1: f64, stiff_tension: bool) -> WirePhysics {
        let core_radius = 0.0005 * self.core_mm;
        let area = PI * core_radius.powi(2);
        let outer_radius = core_radius + 0.001 * self.wrap_mm;
        let copper =
            WINDING_FILL * COPPER_DENSITY * PI * (outer_radius.powi(2) - core_radius.powi(2));
        let density = STEEL_DENSITY * area + copper;
        let stiffness = STEEL_MODULUS * area;
        let bending = PI.powi(2) * stiffness * core_radius.powi(2) / (4.0 * self.length.powi(2));
        // The measured fundamental includes the first bending mode.
        // T + pi² EI/L² = mu (2 L f1)² for a simply supported stiff string.
        // F1 retains the tension convention used by its original calibration.
        let speed = 2.0 * self.length * f1;
        let tension = density * speed * speed - if stiff_tension { bending } else { 0.0 };
        WirePhysics {
            impedance: if stiff_tension {
                (density * tension).sqrt()
            } else {
                density * speed
            },
            stiffness,
            longitudinal_hz: (stiffness / density).sqrt() / (2.0 * self.length),
            inharmonicity: bending / tension,
            copper_share: copper / density,
        }
    }
}

pub(crate) fn struck_strings(grand: ConcertGrand, midi: usize) -> usize {
    let [last_single, last_double] = match grand {
        ConcertGrand::F1 => [32, 44],
        ConcertGrand::Cfx | ConcertGrand::ModelD => [28, 33],
        ConcertGrand::D282 => [28, 34],
    };
    if midi <= last_single {
        1
    } else if midi <= last_double {
        2
    } else {
        3
    }
}

pub(crate) fn nominal(midi: usize, length: f64) -> Wire {
    let note = midi as f64;
    Wire {
        length,
        core_mm: interp(
            note,
            &[
                (21.0, 1.80),
                (27.0, 1.42),
                (33.0, 1.08),
                (36.0, 0.98),
                (44.0, 1.02),
                (46.0, 1.28),
                (60.0, 1.03),
                (72.0, 0.99),
                (84.0, 0.96),
                (96.0, 0.92),
                (108.0, 0.82),
            ],
            true,
        ),
        wrap_mm: interp(
            note,
            &[
                (21.0, 1.08),
                (27.0, 0.64),
                (33.0, 0.38),
                (36.0, 0.27),
                (44.0, 0.15),
                (46.0, 0.0),
            ],
            false,
        ),
    }
}

// CFX 2012 Yamaha parts handbook, §8-12. End MIDI note and nominal
// diameter in mm by music-wire size. The length and wound-wire curves are estimates.
const CFX_STEEL: [(usize, f64); 11] = [
    (44, 1.175),
    (50, 1.125),
    (57, 1.075),
    (63, 1.025),
    (71, 0.975),
    (77, 0.950),
    (83, 0.925),
    (91, 0.900),
    (96, 0.875),
    (100, 0.850),
    (104, 0.825),
];

// D-274 plain-string lengths from selected anchors in Chabassier and
// Duruflé, INRIA RT-0425, appendix A. Use the report's effective wire sizes.
const D_LENGTH: &[(f64, f64)] = &[
    (41.0, 1.837),
    (48.0, 1.259),
    (60.0, 0.657),
    (72.0, 0.344),
    (84.0, 0.180),
    (96.0, 0.095),
    (108.0, 0.049),
];
const D_STEEL: &[(f64, f64)] = &[
    (41.0, 1.117),
    (48.0, 1.063),
    (60.0, 1.006),
    (72.0, 0.932),
    (84.0, 0.891),
    (96.0, 0.831),
    (108.0, 0.735),
];

pub(crate) fn concert_wire(grand: ConcertGrand, midi: usize) -> Option<Wire> {
    let n = midi as f64;
    let wound = |lengths, cores, wraps| Wire {
        length: interp(n, lengths, true),
        core_mm: interp(n, cores, true),
        wrap_mm: interp(n, wraps, false),
    };
    Some(match grand {
        ConcertGrand::F1 => return None,
        ConcertGrand::Cfx if midi < 41 => wound(
            &[(21.0, 2.04), (28.0, 1.88), (33.0, 1.70), (40.0, 1.43)],
            &[
                (21.0, 1.56),
                (28.0, 1.37),
                (29.0, 1.19),
                (34.0, 1.02),
                (40.0, 0.94),
            ],
            &[
                (21.0, 1.28),
                (28.0, 0.90),
                (29.0, 0.67),
                (34.0, 0.51),
                (40.0, 0.38),
            ],
        ),
        ConcertGrand::Cfx => Wire {
            length: interp(
                n,
                &[
                    (41.0, 1.830),
                    (48.0, 1.263),
                    (60.0, 0.661),
                    (72.0, 0.350),
                    (84.0, 0.188),
                    (96.0, 0.099),
                    (108.0, 0.050),
                ],
                true,
            ),
            core_mm: CFX_STEEL
                .iter()
                .find(|(end, _)| midi <= *end)
                .map_or(0.800, |(_, mm)| *mm),
            wrap_mm: 0.0,
        },
        // Convert effective density to a copper annulus around the steel core.
        ConcertGrand::ModelD if midi < 41 => {
            let core_mm = interp(
                n,
                &[
                    (21.0, 1.48),
                    (25.0, 1.505),
                    (30.0, 1.370),
                    (33.0, 1.207),
                    (36.0, 1.051),
                    (40.0, 0.937),
                ],
                true,
            );
            let effective_density = interp(
                n,
                &[
                    (21.0, 65_000.0),
                    (24.0, 57_787.0),
                    (30.0, 33_851.0),
                    (33.0, 27_588.0),
                    (36.0, 23_919.0),
                    (40.0, 20_738.0),
                ],
                true,
            );
            let annulus = (effective_density - STEEL_DENSITY) / (WINDING_FILL * COPPER_DENSITY);
            Wire {
                length: interp(
                    n,
                    &[
                        (21.0, 2.010),
                        (24.0, 2.007),
                        (28.0, 1.938),
                        (33.0, 1.762),
                        (36.0, 1.602),
                        (40.0, 1.378),
                    ],
                    true,
                ),
                core_mm,
                wrap_mm: 0.5 * core_mm * ((1.0 + annulus).sqrt() - 1.0),
            }
        }
        ConcertGrand::ModelD => Wire {
            length: interp(n, D_LENGTH, true),
            core_mm: interp(n, D_STEEL, true),
            wrap_mm: 0.0,
        },
        // The 2026 D-282 specification gives 17 wound notes and the
        // longest bass and middle lengths. Other dimensions are estimates.
        ConcertGrand::D282 if midi < 38 => wound(
            &[(21.0, 2.123), (28.0, 1.99), (34.0, 1.72), (37.0, 1.55)],
            &[
                (21.0, 1.48),
                (28.0, 1.31),
                (29.0, 1.14),
                (35.0, 0.99),
                (37.0, 0.94),
            ],
            &[
                (21.0, 1.23),
                (28.0, 0.83),
                (29.0, 0.62),
                (35.0, 0.47),
                (37.0, 0.43),
            ],
        ),
        ConcertGrand::D282 => Wire {
            length: interp(
                n,
                &[
                    (38.0, 1.9065),
                    (48.0, 1.164),
                    (60.0, 0.619),
                    (72.0, 0.327),
                    (84.0, 0.173),
                    (96.0, 0.092),
                    (108.0, 0.049),
                ],
                true,
            ),
            core_mm: interp(
                n,
                &[
                    (38.0, 1.18),
                    (48.0, 1.14),
                    (60.0, 1.06),
                    (72.0, 1.00),
                    (84.0, 0.95),
                    (96.0, 0.88),
                    (108.0, 0.79),
                ],
                true,
            ),
            wrap_mm: 0.0,
        },
    })
}
