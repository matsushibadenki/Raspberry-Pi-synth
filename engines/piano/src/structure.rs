//! Reduced structural dynamics for the bridge, soundboard and cast-iron plate.
//! Each group represents a local bending pattern. Positive springs couple
//! the bridge to the board and the board to the plate through the rim and
//! braces. We solve the symmetric, mass-normalized stiffness matrix at setup
//! and render its damped normal modes in parallel with the wider soundboard.

use crate::concert::ConcertGrand;
use crate::design::NZONES;
use crate::soundboard::NOUT;
use std::f64::consts::TAU;

type Matrix = [[f64; NZONES]; NZONES];

struct Region {
    ports: [usize; 2],
    shape: [f64; 2],
    frequencies: [f64; 3],
}

// Bridge, local board, and frame frequencies before assembling the joints.
const REGIONS: [Region; 7] = [
    Region {
        ports: [0, 1],
        shape: [1.0, 0.52],
        frequencies: [179.0, 96.0, 143.0],
    },
    Region {
        ports: [1, 0],
        shape: [1.0, -0.42],
        frequencies: [297.0, 161.0, 217.0],
    },
    Region {
        ports: [2, 3],
        shape: [1.0, 0.44],
        frequencies: [534.0, 269.0, 344.0],
    },
    Region {
        ports: [3, 2],
        shape: [1.0, -0.46],
        frequencies: [882.0, 442.0, 571.0],
    },
    Region {
        ports: [4, 3],
        shape: [1.0, 0.39],
        frequencies: [1_470.0, 758.0, 1_008.0],
    },
    Region {
        ports: [5, 4],
        shape: [1.0, 0.35],
        frequencies: [2_490.0, 1_270.0, 1_680.0],
    },
    Region {
        ports: [5, 4],
        shape: [1.0, -0.45],
        frequencies: [4_020.0, 2_210.0, 2_870.0],
    },
];

#[derive(Clone, Copy)]
struct Profile {
    frequency: [f64; 3],
    mass: [f64; 3],
    loss: [f64; 3],
    bridge_joint: [f64; 3],
    frame_joint: f64,
    plate_radiation: f64,
}

impl Profile {
    fn for_grand(grand: ConcertGrand) -> Self {
        // Source specifications describe construction. These effective modal
        // parameters are voicing estimates for that construction.
        match grand {
            // CFX: new crown, stiff one-piece support, reshaped mid-treble bridge.
            ConcertGrand::Cfx => Self {
                frequency: [1.10, 1.04, 1.12],
                mass: [0.85, 1.1, 5.4],
                loss: [1.11, 0.88, 1.15],
                bridge_joint: [0.84, 0.63, 0.58],
                frame_joint: 0.86,
                plate_radiation: 0.62,
            },
            // D-274: tapered double-crown board and treble bell support.
            ConcertGrand::ModelD => Self {
                frequency: [0.92, 0.93, 0.97],
                mass: [1.03, 0.88, 7.7],
                loss: [1.04, 0.64, 0.92],
                bridge_joint: [0.49, 0.51, 0.36],
                frame_joint: 0.51,
                plate_radiation: 0.46,
            },
            // D-282: laminated bridges and three offset plate-to-brace mounts.
            ConcertGrand::D282 => Self {
                frequency: [1.03, 1.09, 1.02],
                mass: [0.94, 0.99, 6.4],
                loss: [0.91, 0.78, 0.82],
                bridge_joint: [0.51, 0.68, 0.73],
                frame_joint: 1.30,
                plate_radiation: 0.88,
            },
            ConcertGrand::F1 => unreachable!("F1 uses the base soundboard"),
        }
    }
}

fn normal_modes(mut stiffness: [[f64; 3]; 3]) -> ([f64; 3], [[f64; 3]; 3]) {
    let mut basis = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    // Jacobi rotations preserve symmetry and the energy norm of the modal basis.
    for _ in 0..8 {
        for (a, b) in [(0, 1), (0, 2), (1, 2)] {
            let cross = stiffness[a][b];
            if cross.abs() <= 1e-13 * (stiffness[a][a] + stiffness[b][b]) {
                continue;
            }
            let slope = (stiffness[b][b] - stiffness[a][a]) / (2.0 * cross);
            let tangent = slope.signum() / (slope.abs() + slope.hypot(1.0));
            let cosine = 1.0 / 1.0_f64.hypot(tangent);
            let sine = tangent * cosine;
            stiffness[a][a] -= tangent * cross;
            stiffness[b][b] += tangent * cross;
            stiffness[a][b] = 0.0;
            stiffness[b][a] = 0.0;
            let k = 3 - a - b;
            let [ka, kb] = [stiffness[k][a], stiffness[k][b]];
            stiffness[k][a] = cosine * ka - sine * kb;
            stiffness[k][b] = sine * ka + cosine * kb;
            stiffness[a][k] = stiffness[k][a];
            stiffness[b][k] = stiffness[k][b];
            for row in &mut basis {
                let [ua, ub] = [row[a], row[b]];
                row[a] = cosine * ua - sine * ub;
                row[b] = sine * ua + cosine * ub;
            }
        }
    }
    (std::array::from_fn(|i| stiffness[i][i].sqrt()), basis)
}

struct Mode {
    ports: [usize; 2],
    win: [f64; 2],
    rotation: [f64; 2],
    state: [f64; 2],
    /// Pressure radiated by the bridge and board (real) and frame (complex).
    wood_pickup: f64,
    frame_pickup: f64,
    pan: [f64; 2],
}

struct Network {
    modes: Vec<Mode>,
    y_inst: Matrix,
    h: [f64; NZONES],
}

impl Network {
    fn new(fs: f64, grand: ConcertGrand) -> Self {
        let profile = Profile::for_grand(grand);
        let mass_root = profile.mass.map(f64::sqrt);
        let mut network = Self {
            modes: Vec::with_capacity(3 * REGIONS.len()),
            y_inst: [[0.0; NZONES]; NZONES],
            h: [0.0; NZONES],
        };
        for (index, region) in REGIONS.iter().enumerate() {
            let band = (index / 2).min(2);
            let angular: [f64; 3] =
                std::array::from_fn(|i| TAU * region.frequencies[i] * profile.frequency[i]);
            let mut stiffness = [[0.0; 3]; 3];
            for i in 0..3 {
                stiffness[i][i] = angular[i].powi(2);
            }
            // Springs expressed in physical coordinates and transformed by M^-1/2.
            for (a, b, spring) in [
                (
                    0,
                    1,
                    profile.bridge_joint[band] * profile.mass[0] * angular[1].powi(2),
                ),
                (
                    1,
                    2,
                    profile.frame_joint * profile.mass[1] * angular[1].powi(2),
                ),
            ] {
                stiffness[a][a] += spring / profile.mass[a];
                stiffness[b][b] += spring / profile.mass[b];
                stiffness[a][b] = -spring / (mass_root[a] * mass_root[b]);
                stiffness[b][a] = stiffness[a][b];
            }
            let (rates, basis) = normal_modes(stiffness);
            for (i, omega) in rates.into_iter().enumerate() {
                if omega >= TAU * 0.42 * fs {
                    continue;
                }
                let hz = omega / TAU;
                let projected: [f64; 3] = std::array::from_fn(|j| basis[j][i] / mass_root[j]);
                let base_loss = [12.0 + 0.065 * hz, 9.0 + 0.036 * hz, 11.0 + 0.024 * hz];
                let alpha: f64 = (0..3)
                    .map(|j| basis[j][i].powi(2) * base_loss[j] * profile.loss[j])
                    .sum();
                let radius = (-alpha / fs).exp();
                let (sin, cos) = (omega / fs).sin_cos();
                // Feed and observe the same port shape for a reciprocal load.
                // Bound the peak driving-point mobility of each structural mode.
                let participation = (0.26 * projected[0]).clamp(
                    -(2.0 * alpha * 0.0011).sqrt(),
                    (2.0 * alpha * 0.0011).sqrt(),
                ) / fs.sqrt();
                let win = region.shape.map(|shape| participation * shape);
                for (a, &port_a) in region.ports.iter().enumerate() {
                    for (b, &port_b) in region.ports.iter().enumerate() {
                        network.y_inst[port_a][port_b] += 0.5 * win[a] * win[b];
                    }
                }
                let radiation_scale = (48_000.0 / fs).sqrt();
                let wood_pickup = radiation_scale * (0.43 * projected[0] + 3.3 * projected[1]);
                let frame_pickup = radiation_scale * profile.plate_radiation * projected[2];
                let pan = 0.11 * (region.ports[0] as f64 - 2.4);
                network.modes.push(Mode {
                    ports: region.ports,
                    win,
                    rotation: [radius * cos, radius * sin],
                    state: [0.0; 2],
                    wood_pickup,
                    frame_pickup,
                    pan: [1.0 - pan, 1.0 + pan],
                });
            }
        }
        network
    }

    fn step(&mut self, force: &[f32; NZONES], scale: f64, radiation: &mut [f32; NOUT]) {
        self.h = [0.0; NZONES];
        let mut output = [0.0; 4];
        for mode in &mut self.modes {
            let [left, right] = mode.ports;
            let kick = scale
                * (mode.win[0] * f64::from(force[left]) + mode.win[1] * f64::from(force[right]));
            let [real, imag] = mode.state;
            let [cos, sin] = mode.rotation;
            let velocity = real + kick;
            mode.state = [cos * velocity - sin * imag, sin * velocity + cos * imag];
            self.h[left] += mode.win[0] * mode.state[0];
            self.h[right] += mode.win[1] * mode.state[0];
            let wood = mode.wood_pickup * velocity;
            let plate = mode.frame_pickup * (0.48 * velocity + 0.70 * imag);
            output[0] += (wood + plate) * mode.pan[0];
            output[1] += (wood + plate) * mode.pan[1];
            output[2] += 0.42 * wood;
            output[3] += 0.52 * plate;
        }
        radiation[0] += (scale * output[0]) as f32;
        radiation[1] += (scale * output[1]) as f32;
        for (i, sample) in radiation[2..].iter_mut().enumerate() {
            *sample += (scale
                * (output[2]
                    + if i % 2 == 0 {
                        output[3]
                    } else {
                        -0.45 * output[3]
                    })) as f32;
        }
    }

    fn clear(&mut self) {
        for mode in &mut self.modes {
            mode.state = [0.0; 2];
        }
        self.h = [0.0; NZONES];
    }
}

pub(crate) struct Structure {
    networks: [Network; 3],
    weights: [f64; 3],
    scales: [f64; 3],
    target: [f64; 3],
    remaining: usize,
    pub(crate) y_inst: Matrix,
}

impl Structure {
    pub(crate) fn new(fs: f64) -> Self {
        Self {
            networks: [ConcertGrand::Cfx, ConcertGrand::ModelD, ConcertGrand::D282]
                .map(|grand| Network::new(fs, grand)),
            weights: [0.0; 3],
            scales: [0.0; 3],
            target: [0.0; 3],
            remaining: 0,
            y_inst: [[0.0; NZONES]; NZONES],
        }
    }

    pub(crate) fn select(&mut self, grand: ConcertGrand, frames: usize) {
        self.target = match grand {
            ConcertGrand::F1 => [0.0; 3],
            ConcertGrand::Cfx => [1.0, 0.0, 0.0],
            ConcertGrand::ModelD => [0.0, 1.0, 0.0],
            ConcertGrand::D282 => [0.0, 0.0, 1.0],
        };
        self.remaining = frames;
        if frames == 0 {
            self.apply(self.target);
        }
    }

    fn apply(&mut self, weights: [f64; 3]) {
        self.y_inst = [[0.0; NZONES]; NZONES];
        for (i, (network, weight)) in self.networks.iter_mut().zip(weights).enumerate() {
            if weight == 0.0 {
                if self.weights[i] > 0.0 {
                    network.clear();
                }
            } else {
                for (row, source) in self.y_inst.iter_mut().zip(network.y_inst) {
                    for (y, entry) in row.iter_mut().zip(source) {
                        *y += weight * entry;
                    }
                }
            }
        }
        self.weights = weights;
        // Apply the same impedance transformer to the force and velocity sides.
        self.scales = weights.map(f64::sqrt);
    }

    pub(crate) fn advance_mix(&mut self, frames: usize) -> bool {
        if self.remaining == 0 {
            return false;
        }
        let weights = if frames >= self.remaining {
            self.target
        } else {
            let t = frames as f64 / self.remaining as f64;
            std::array::from_fn(|i| self.weights[i] + (self.target[i] - self.weights[i]) * t)
        };
        self.remaining = self.remaining.saturating_sub(frames);
        self.apply(weights);
        true
    }

    pub(crate) fn add_history(&self, history: &mut [f64; NZONES]) {
        for (network, scale) in self.networks.iter().zip(self.scales) {
            if scale > 0.0 {
                for (h, tail) in history.iter_mut().zip(network.h) {
                    *h += scale * tail;
                }
            }
        }
    }

    pub(crate) fn step(&mut self, force: &[f32; NZONES], radiation: &mut [f32; NOUT]) {
        for (network, scale) in self.networks.iter_mut().zip(self.scales) {
            if scale > 0.0 {
                network.step(force, scale, radiation);
            }
        }
    }

    pub(crate) fn is_quiet(&self) -> bool {
        self.networks
            .iter()
            .zip(self.scales)
            .all(|(network, scale)| {
                scale == 0.0
                    || network.modes.iter().all(|mode| {
                        let pickup = mode.wood_pickup.abs() + mode.frame_pickup.abs();
                        (mode.state[0].abs() + mode.state[1].abs()) * scale * pickup < 1.0e-7
                    })
            })
    }

    pub(crate) fn reset(&mut self) {
        for network in &mut self.networks {
            network.clear();
        }
        self.remaining = 0;
        self.apply(self.target);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn structural_modes_are_reciprocal_and_route_bridge_motion_to_the_plate() {
        let mut traces = Vec::new();
        for grand in [ConcertGrand::Cfx, ConcertGrand::ModelD, ConcertGrand::D282] {
            let mut structure = Structure::new(48_000.0);
            structure.select(grand, 0);
            for i in 0..NZONES {
                assert!(structure.y_inst[i][i] > 0.0);
                for j in 0..NZONES {
                    assert!((structure.y_inst[i][j] - structure.y_inst[j][i]).abs() < 1e-14);
                }
            }
            let mut force = [0.0; NZONES];
            force[0] = 1.0;
            let mut radiation = [0.0; NOUT];
            structure.step(&force, &mut radiation);
            let mut history = [0.0; NZONES];
            structure.add_history(&mut history);
            assert!(history[0] > 0.0 && history[1] > 0.0);
            let mut plate_energy = 0.0;
            for _ in 0..1024 {
                radiation = [0.0; NOUT];
                structure.step(&[0.0; NZONES], &mut radiation);
                // The far feeds use different relative phase for plate radiation.
                plate_energy += (radiation[2] - radiation[3]).powi(2);
            }
            assert!(plate_energy > 1e-8);
            traces.push(plate_energy);
        }
        assert!(traces
            .windows(2)
            .all(|pair| (pair[0] - pair[1]).abs() > 1e-7));
    }

    #[test]
    fn changing_profiles_shares_the_port_and_clears_the_released_structure() {
        let mut structure = Structure::new(48_000.0);
        structure.select(ConcertGrand::ModelD, 0);
        let old = structure.y_inst;
        structure.select(ConcertGrand::D282, 12);
        assert_eq!(structure.y_inst, old);
        structure.advance_mix(6);
        assert_eq!(structure.weights, [0.0, 0.5, 0.5]);
        structure.step(&[1.0; NZONES], &mut [0.0; NOUT]);
        structure.advance_mix(6);
        assert_eq!(structure.weights, [0.0, 0.0, 1.0]);
        assert!(structure.networks[1]
            .modes
            .iter()
            .all(|mode| mode.state == [0.0; 2]));
        structure.select(ConcertGrand::F1, 3);
        structure.advance_mix(3);
        assert_eq!(structure.y_inst, [[0.0; NZONES]; NZONES]);
        assert!(structure.is_quiet());
    }
}
