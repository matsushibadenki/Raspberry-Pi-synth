//! Three radiation bands placed over the soundboard and heard at two ear pairs.
//! Mirror sources give the first reflection from the hinged lid. Scattering
//! paths carry board radiation around the case. Coordinates in metres are
//! a nominal grand, with the keyboard edge at y = 0.

use crate::acoustics::{direct_origin, distance, AIR_SPEED, BOARD_SOURCES, LISTENER_EARS};

const HINGE: [f64; 3] = [-0.64, 0.0, 0.17];
type Bands = [[f32; 2]; 3];

// Approximate scattering centres on the inner rim and beneath the board.
// Underside paths begin with the opposite polarity of the moving board.
const CASE_PATCHES: [([f64; 3], [f64; 3]); 4] = [
    ([-0.62, 0.71, 0.10], [0.07, 0.16, 0.10]),
    ([0.63, 0.91, 0.13], [0.05, 0.10, 0.055]),
    ([0.07, 1.85, -0.15], [-0.07, -0.060, -0.014]),
    ([0.02, 0.05, -0.18], [-0.11, -0.075, -0.020]),
];

fn mirror(source: [f64; 3], degrees: f64) -> [f64; 3] {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let normal = [-sin, 0.0, cos];
    let offset = normal[0] * (source[0] - HINGE[0]) + normal[2] * (source[2] - HINGE[2]);
    std::array::from_fn(|i| source[i] - 2.0 * offset * normal[i])
}

fn lid_path(source: [f64; 3], ear: [f64; 3], angle: f64, seat: usize) -> f64 {
    let (sin, cos) = angle.to_radians().sin_cos();
    let image = mirror(source, angle);
    let plane = |p: [f64; 3]| -sin * (p[0] - HINGE[0]) + cos * (p[2] - HINGE[2]);
    if plane(ear) < 0.0 {
        let t = plane(image) / (plane(image) - plane(ear));
        let hit: [f64; 3] = std::array::from_fn(|i| image[i] + t * (ear[i] - image[i]));
        let across = cos * (hit[0] - HINGE[0]) + sin * (hit[2] - HINGE[2]);
        if (0.0..=1.35).contains(&across) && (0.07..=1.98).contains(&hit[1]) {
            return distance(image, ear);
        }
    }
    // Outside the finite reflector, use the shortest estimated route
    // around the keyboard edge or the open side.
    let edge = if seat == 0 {
        let across = (0.5 * (source[0] + ear[0]) - HINGE[0]).clamp(0.0, 1.35);
        [HINGE[0] + across * cos, 0.07, HINGE[2] + across * sin]
    } else {
        [
            HINGE[0] + 1.35 * cos,
            0.5 * (source[1] + ear[1]),
            HINGE[2] + 1.35 * sin,
        ]
    };
    distance(source, edge) + distance(edge, ear)
}

struct Path {
    delay: usize,
    fraction: f32,
    weight: [f32; 2],
}

impl Path {
    fn new(fs: f64, metres: f64, gain: f64, ear: usize, side: f64) -> Self {
        let delay = metres.max(0.0) * fs / AIR_SPEED;
        let mut weight = [(0.5 * gain * (1.0 - side)) as f32; 2];
        weight[ear] = (0.5 * gain * (1.0 + side)) as f32;
        Self {
            delay: delay as usize,
            fraction: delay.fract() as f32,
            weight,
        }
    }
}

struct Receiver {
    direct: [[Path; 3]; 2],
    reflections: [[[Path; 3]; 2]; 3],
    case: [[[Path; CASE_PATCHES.len()]; 3]; 2],
}

impl Receiver {
    fn new(fs: f64, seat: usize) -> Self {
        let ears = LISTENER_EARS[seat];
        let origin = direct_origin(seat);
        let direct = std::array::from_fn(|ear| {
            std::array::from_fn(|band| {
                let length = distance(ears[ear], BOARD_SOURCES[band]);
                let other = distance(ears[1 - ear], BOARD_SOURCES[band]);
                let shadow = ((other - length) * 2.2).clamp(-0.22, 0.22) * [0.10, 0.55, 1.0][band];
                let reference = [1.35, 2.40][seat];
                let gain = (reference / length).clamp(0.76, 1.19)
                    * [1.04, 1.02, 0.95][band]
                    * (1.0 + shadow);
                Path::new(fs, length - origin, gain, ear, [0.69, 0.84, 0.93][band])
            })
        });
        let reflections = [0.0, 19.0, 38.0].map(|angle| {
            std::array::from_fn(|ear| {
                std::array::from_fn(|band| {
                    let length = lid_path(BOARD_SOURCES[band], ears[ear], angle, seat);
                    let direct_length = distance(ears[ear], BOARD_SOURCES[band]);
                    let opening = angle / 38.0;
                    // The finite panel redistributes mid and high frequencies
                    // toward the open side. Bass bends around its edges.
                    let reflectivity = if seat == 0 {
                        [0.10, 0.22 - 0.04 * opening, 0.09 + 0.12 * opening][band]
                    } else {
                        [0.08, 0.15 + 0.20 * opening, 0.10 + 0.33 * opening][band]
                    };
                    Path::new(
                        fs,
                        length.max(direct_length) - origin,
                        reflectivity * direct_length / length,
                        ear,
                        0.52,
                    )
                })
            })
        });
        let case = std::array::from_fn(|ear| {
            std::array::from_fn(|band| {
                let source = BOARD_SOURCES[band];
                let receiver = ears[ear];
                let direct_length = distance(source, receiver);
                CASE_PATCHES.map(|(patch, gain)| {
                    let length = distance(source, patch) + distance(patch, receiver);
                    Path::new(fs, length - origin, gain[band] * direct_length / length, ear, 0.38)
                })
            })
        });
        Self {
            direct,
            reflections,
            case,
        }
    }
}

fn split_bands(low: &mut [[f32; 2]; 2], input: [f32; 2], coefficients: [f32; 2]) -> Bands {
    for (band, coefficient) in low.iter_mut().zip(coefficients) {
        for (state, sample) in band.iter_mut().zip(input) {
            *state += coefficient * (sample - *state);
        }
    }
    let [bass, mid] = *low;
    [
        bass,
        std::array::from_fn(|i| mid[i] - bass[i]),
        std::array::from_fn(|i| input[i] - mid[i]),
    ]
}

#[inline(always)]
fn read_path(history: &[Bands], head: usize, path: &Path, band: usize) -> f32 {
    let mask = history.len() - 1;
    let offset = head.wrapping_sub(path.delay);
    let [a, b] = history[offset & mask][band];
    let [c, d] = history[offset.wrapping_sub(1) & mask][band];
    (a + path.fraction * (c - a)) * path.weight[0]
        + (b + path.fraction * (d - b)) * path.weight[1]
}

pub(crate) struct Lid {
    receivers: [Receiver; 2],
    history: Vec<Bands>,
    board_history: Vec<Bands>,
    head: usize,
    low: [[f32; 2]; 2],
    board_low: [[f32; 2]; 2],
    coefficients: [f32; 2],
    tail: usize,
}

impl Lid {
    pub(crate) fn new(fs: f64) -> Self {
        let receivers = std::array::from_fn(|seat| Receiver::new(fs, seat));
        let max_delay = receivers
            .iter()
            .flat_map(|receiver| {
                receiver
                    .direct
                    .iter()
                    .chain(receiver.reflections.iter().flatten())
                    .flatten()
            })
            .map(|path| path.delay)
            .max()
            .unwrap();
        let max_case_delay = receivers.iter().flat_map(|receiver| receiver.case.iter().flatten().flatten())
            .map(|path| path.delay).max().unwrap();
        let size = (max_delay.max(max_case_delay) + 2).next_power_of_two();
        Self {
            receivers,
            history: vec![[[0.0; 2]; 3]; size],
            board_history: vec![[[0.0; 2]; 3]; size],
            head: 0,
            low: [[0.0; 2]; 2],
            board_low: [[0.0; 2]; 2],
            coefficients: [280.0, 2_150.0]
                .map(|hz| -(-std::f64::consts::TAU * hz / fs).exp_m1() as f32),
            tail: 0,
        }
    }

    pub(crate) fn step(
        &mut self,
        input: [f32; 2],
        board: [f32; 2],
        case_gains: [f32; 3],
        opening: f32,
        reflection: f32,
        audience: f32,
    ) -> [f32; 2] {
        let bands = split_bands(&mut self.low, input, self.coefficients);
        let board_bands = split_bands(&mut self.board_low, board, self.coefficients);
        self.history[self.head] = bands;
        self.board_history[self.head] = board_bands;
        let mask = self.history.len() - 1;
        let read = |path: &Path, band| read_path(&self.history, self.head, path, band);
        let position = 2.0 * opening.clamp(0.0, 1.0);
        let lower = (position as usize).min(1);
        let blend = position - lower as f32;
        let receive = |receiver: &Receiver| {
            std::array::from_fn(|ear| {
                let mut output = 0.0;
                for (band, path) in receiver.direct[ear].iter().enumerate() {
                    let transmission = 1.0 - reflection * (1.0 - opening) * [0.0, 0.12, 0.47][band];
                    output += transmission * read(path, band);
                    if reflection > 0.0 {
                        let reflected = match blend {
                            0.0 => read(&receiver.reflections[lower][ear][band], band),
                            1.0 => read(&receiver.reflections[lower + 1][ear][band], band),
                            _ => {
                                (1.0 - blend) * read(&receiver.reflections[lower][ear][band], band)
                                    + blend
                                        * read(&receiver.reflections[lower + 1][ear][band], band)
                            }
                        };
                        output += reflection * reflected;
                    }
                    if case_gains[band] != 0.0 {
                        let early = receiver.case[ear][band].iter()
                            .map(|path| read_path(&self.board_history, self.head, path, band))
                            .sum::<f32>();
                        output += case_gains[band] * early;
                    }
                }
                output
            })
        };
        let output = if audience <= 0.0 {
            receive(&self.receivers[0])
        } else if audience >= 1.0 {
            receive(&self.receivers[1])
        } else {
            let player = receive(&self.receivers[0]);
            let far = receive(&self.receivers[1]);
            std::array::from_fn(|i| player[i] + audience * (far[i] - player[i]))
        };
        self.head = (self.head + 1) & mask;
        if bands.iter().chain(&board_bands).flatten().any(|sample| sample.abs() > 1e-7) {
            self.tail = self.history.len();
        } else {
            self.tail = self.tail.saturating_sub(1);
        }
        output
    }

    pub(crate) fn reset(&mut self) {
        self.history.fill([[0.0; 2]; 3]);
        self.board_history.fill([[0.0; 2]; 3]);
        self.low = [[0.0; 2]; 2];
        self.board_low = [[0.0; 2]; 2];
        self.head = 0;
        self.tail = 0;
    }

    pub(crate) fn is_quiet(&self) -> bool {
        self.tail == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lid_and_seat_change_stereo_and_high_frequency_response() {
        for fs in [44_100.0, 48_000.0, 96_000.0] {
            let mut lid = Lid::new(fs);
            let mut energy = |frequency: f64, opening, seat| {
                lid.reset();
                let frames = (0.09 * fs) as usize;
                let mut power = [0.0; 2];
                for n in 0..frames {
                    let input = (std::f64::consts::TAU * frequency * n as f64 / fs).sin() as f32;
                    let output = lid.step([input; 2], [0.0; 2], [0.0; 3], opening, 1.0, seat);
                    if n > frames / 2 {
                        for (p, sample) in power.iter_mut().zip(output) {
                            *p += sample * sample;
                        }
                    }
                }
                power
            };
            let closed_high = energy(5_000.0, 0.0, 0.0);
            let open_high = energy(5_000.0, 1.0, 0.0);
            assert!(open_high[0] + open_high[1] > 1.5 * (closed_high[0] + closed_high[1]));
            let audience = energy(5_000.0, 1.0, 1.0);
            assert!((audience[0] / audience[1] - open_high[0] / open_high[1]).abs() > 0.02);
            let closed_bass = energy(80.0, 0.0, 0.0);
            let open_bass = energy(80.0, 1.0, 0.0);
            assert!((closed_bass[0] / open_bass[0] - 1.0).abs() < 0.25);
            lid.reset();
            assert!(lid.is_quiet());
            assert_eq!(lid.step([0.0; 2], [0.0; 2], [0.0; 3], 1.0, 1.0, 0.0), [0.0; 2]);
        }
    }

    #[test]
    fn early_case_reflections_follow_board_and_seat_without_a_direct_feed() {
        for fs in [44_100.0, 48_000.0, 96_000.0] {
            let mut lid = Lid::new(fs);
            let mut impulse = |board_impulse, gains, seat| {
                lid.reset();
                let frames = (0.026 * fs) as usize;
                (0..frames).map(|index| {
                    let board = if index == 0 { board_impulse } else { [0.0; 2] };
                    lid.step([0.0; 2], board, gains, 0.5, 0.0, seat)
                }).collect::<Vec<_>>()
            };
            let player = impulse([1.0, 0.65], [1.0; 3], 0.0);
            let audience = impulse([1.0, 0.65], [1.0; 3], 1.0);
            let onset = |samples: &[[f32; 2]]| {
                samples.iter().position(|pair| pair.iter().any(|&v| v.abs() > 1e-6)).unwrap()
            };
            for response in [&player, &audience] {
                let seconds = onset(response) as f64 / fs;
                assert!((0.0004..0.008).contains(&seconds), "{seconds:?}");
                let power: f32 = response.iter().flatten().map(|v| v * v).sum();
                assert!(power > 1e-4 && power < 0.3);
                assert!(response.iter().any(|[l, r]| (l - r).abs() > 1e-3));
            }
            assert!(player.iter().zip(&audience).any(|(a, b)| (a[0] - b[0]).abs() > 0.01));
            assert!(impulse([1.0; 2], [0.0; 3], 0.0).iter().flatten().all(|&x| x == 0.0));
            assert!(impulse([0.0; 2], [1.0; 3], 0.0).iter().flatten().all(|&x| x == 0.0));
            let bass_only = impulse([1.0, 0.65], [1.0, 0.0, 0.0], 0.0);
            assert_ne!(bass_only, player);
            assert!(lid.is_quiet());
        }
    }
}
