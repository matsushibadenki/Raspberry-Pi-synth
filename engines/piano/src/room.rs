//! The room the piano stands in: early reflections from the image sources of
//! a shoebox room, followed by a feedback delay network for the diffuse
//! field. Nothing here is recorded; the direct sound bypasses this module, so
//! it adds no latency.

use crate::acoustics::{direct_origin, distance, AIR_SPEED, BOARD_SOURCES, LISTENER_EARS};
use crate::bank::CHUNK;
use crate::equalizer::Equalizer;
use crate::simd::axpy;

/// Nominal distance used to scale early reflection gains for the dry pickup.
const EARLY_REFERENCE: f64 = 0.86;
const NL: usize = 8;
/// Number of feeds (directions in which the piano's radiation is known).
pub const NF: usize = 4;
const LINE_MS: [f64; NL] = [29.7, 34.3, 39.1, 43.9, 50.3, 56.9, 63.7, 71.3];

struct RoomProfile {
    dimensions: [f64; 3],
    origin: [f64; 3],
    /// Amplitude reflection coefficients for the low and high face of each axis.
    surfaces: [[f64; 2]; 3],
    early_cutoff: f64,
    predelay: f64,
    delay_scale: f64,
    decay: f64,
    high_decay_ratio: f64,
    late_db: f64,
}

// Shoebox approximations. The nominal occupied decay and hall dimensions
// anchor each model. Placement, reflection coefficients and diffusion are voiced.
const PROFILES: [RoomProfile; 4] = [
    RoomProfile {
        dimensions: [9.6, 7.1, 3.9], origin: [4.14, 2.64, 0.96],
        surfaces: [[0.80, 0.82], [0.78, 0.84], [0.67, 0.76]],
        early_cutoff: 7000.0, predelay: 0.012, delay_scale: 1.0,
        decay: 1.0, high_decay_ratio: 0.60, late_db: -5.0,
    },
    RoomProfile { // Vienna Musikverein
        dimensions: [19.1, 48.9, 17.75], origin: [8.75, 3.5, 1.8],
        surfaces: [[0.87, 0.82], [0.91, 0.70], [0.78, 0.90]],
        early_cutoff: 7400.0, predelay: 0.026, delay_scale: 1.09,
        decay: 2.05, high_decay_ratio: 0.68, late_db: -1.5,
    },
    RoomProfile { // Amsterdam Concertgebouw
        dimensions: [29.0, 44.0, 17.5], origin: [13.6, 4.7, 2.0],
        surfaces: [[0.86, 0.88], [0.88, 0.65], [0.70, 0.86]],
        early_cutoff: 6200.0, predelay: 0.037, delay_scale: 1.22,
        decay: 2.0, high_decay_ratio: 0.52, late_db: -3.0,
    },
    RoomProfile { // Boston Symphony Hall
        dimensions: [22.86, 43.5, 18.59], origin: [10.5, 3.0, 1.7],
        surfaces: [[0.81, 0.85], [0.89, 0.64], [0.76, 0.84]],
        early_cutoff: 6800.0, predelay: 0.021, delay_scale: 1.15,
        decay: 1.85, high_decay_ratio: 0.59, late_db: -4.0,
    },
];

/// All networks are built off the render thread. Only audible rooms run.
pub struct RoomReverb {
    rooms: [Room; PROFILES.len()],
    mix: [f32; PROFILES.len()],
    selected: usize,
    fade_step: f32,
    pub quiet: bool,
}

impl RoomReverb {
    pub fn new(fs: f64) -> Self {
        Self {
            rooms: std::array::from_fn(|i| Room::new(fs, &PROFILES[i])),
            mix: [1.0, 0.0, 0.0, 0.0],
            selected: 0,
            fade_step: (1.0 / (0.045 * fs)) as f32,
            quiet: true,
        }
    }

    pub fn select(&mut self, index: usize) {
        self.selected = index.min(PROFILES.len() - 1);
        if self.quiet {
            self.mix = std::array::from_fn(|i| if i == self.selected { 1.0 } else { 0.0 });
        }
    }

    pub fn set_decay(&mut self, seconds: f64) {
        for (room, profile) in self.rooms.iter_mut().zip(PROFILES.iter()) {
            // Maintain the knob's previous range and place each hall's
            // nominal decay at the studio's 1.0-second setting.
            let decay = if seconds <= 1.0 {
                0.25 + (profile.decay - 0.25) * ((seconds - 0.25) / 0.75)
            } else {
                profile.decay + (3.25 - profile.decay) * ((seconds - 1.0) / 2.25)
            };
            room.set_decay(decay);
        }
    }

    pub fn reset(&mut self) {
        for room in &mut self.rooms { room.reset(); }
        self.mix = std::array::from_fn(|i| if i == self.selected { 1.0 } else { 0.0 });
        self.quiet = true;
    }

    pub fn process(&mut self, x: &[[f32; CHUNK]; NF], n: usize, audience: f32,
        wl: &mut [f32; CHUNK], wr: &mut [f32; CHUNK]) {
        if self.mix[self.selected] == 1.0 {
            let room = &mut self.rooms[self.selected];
            room.process(x, n, audience, wl, wr);
            self.quiet = room.quiet;
            return;
        }
        wl[..n].fill(0.0);
        wr[..n].fill(0.0);
        let speed = self.fade_step / (1.0 - self.mix[self.selected]);
        self.quiet = true;
        for (i, (room, mix)) in self.rooms.iter_mut().zip(&mut self.mix).enumerate() {
            let target = if i == self.selected { 1.0 } else { 0.0 };
            if *mix == 0.0 && target == 0.0 { continue; }
            let (mut left, mut right) = ([0.0; CHUNK], [0.0; CHUNK]);
            room.process(x, n, audience, &mut left, &mut right);
            for sample in 0..n {
                let blend = (speed * (sample + 1) as f32).min(1.0);
                let gain = *mix + (target - *mix) * blend;
                wl[sample] += gain * left[sample];
                wr[sample] += gain * right[sample];
            }
            let blend = (speed * n as f32).min(1.0);
            *mix = if blend == 1.0 { target } else { *mix + (target - *mix) * blend };
            if *mix == 0.0 { room.reset(); }
            self.quiet &= room.quiet;
        }
    }
}

struct Reflection {
    delay: usize,
    gains: [f32; 2],
    direction: usize,
}

/// Short Schroeder allpasses spread the sparse first returns from the long
/// delay lines. They sit outside the feedback matrix so RT60 stays independent
/// of diffusion. Different paths at the two ears avoid a single flutter echo.
struct Diffuser {
    delay: Vec<f32>,
    head: usize,
    gain: f32,
}

impl Diffuser {
    fn new(fs: f64, ms: f64, gain: f32) -> Self {
        let frames = (fs * ms * 0.001).round() as usize | 1;
        Self { delay: vec![0.0; frames], head: 0, gain }
    }

    #[inline]
    fn step(&mut self, input: f32) -> f32 {
        let output = self.delay[self.head] - self.gain * input;
        self.delay[self.head] = input + self.gain * output;
        self.head += 1;
        if self.head == self.delay.len() {
            self.head = 0;
        }
        output
    }
}

struct Room {
    /// One delay line per radiation direction of the piano.
    bufs: [Vec<f32>; NF],
    mask: usize,
    wpos: usize,
    /// Reflection paths per seat and ear.
    taps: [[Vec<Reflection>; 2]; 2],
    er_c: f32,
    er_s: [f32; 2],
    pre: usize,
    lines: [Vec<f32>; NL],
    pos: [usize; NL],
    fs: f64,
    high_decay_ratio: f64,
    g: [f32; NL],
    b: [f32; NL],
    lp: [f32; NL],
    diffusers: [[Diffuser; 3]; 2],
    late_eq: Equalizer,
    late_gain: f32,
    quiet_hold: usize,
    tail: usize,
    pub quiet: bool,
}

impl Room {
    fn new(fs: f64, profile: &RoomProfile) -> Room {
        let mut r = Room::build(fs, profile);
        // Calibrate the diffuse level from the network's own impulse response.
        let mut e = 0.0f64;
        let n = (2.5 * profile.decay * fs) as usize;
        for i in 0..n {
            let x = if i == 0 { 1.0 } else { 0.0 };
            let (l, rr) = r.late([x; NF]);
            e += 0.5 * (l as f64 * l as f64 + rr as f64 * rr as f64);
        }
        r.reset();
        // the test impulse was coherent in all feeds; real feeds add in power
        r.late_gain = (10f64.powf(profile.late_db / 10.0) / e).sqrt() as f32;
        r
    }

    fn build(fs: f64, profile: &RoomProfile) -> Room {
        let taps = std::array::from_fn(|seat| build_reflections(fs, seat, profile));
        let max_delay = taps.iter().flatten().flatten().map(|tap| tap.delay + 1).max().unwrap();
        // (a chunk is written before its reflections are read)
        let size = (max_delay + CHUNK + 2).next_power_of_two();
        let lines = LINE_MS.map(|ms| vec![0.0; ((ms * profile.delay_scale * 0.001 * fs).round() as usize) | 1]);
        let pre = (profile.predelay * fs) as usize;
        // Keep rendering across gaps between arrivals, including input that
        // has entered the longest feedback line but has yet to be heard.
        let quiet_hold = max_delay.max(pre + lines.iter().map(Vec::len).max().unwrap()) + CHUNK;
        // Restore some singing partials in the diffuse field without lifting
        // bass buildup or the very top of the hammer noise spectrum.
        let mut late_eq = Equalizer::default();
        late_eq.set(0, fs, 2_100.0, 3.8, 0.72, 0);
        let diffusers = [[1.47, 3.13, 5.23], [1.83, 2.71, 5.57]].map(|times| {
            std::array::from_fn(|i| Diffuser::new(fs, times[i], [0.57, -0.53, 0.49][i]))
        });
        let mut room = Room {
            bufs: std::array::from_fn(|_| vec![0.0; size]),
            mask: size - 1,
            wpos: 0,
            taps,
            er_c: (-2.0 * std::f64::consts::PI * profile.early_cutoff / fs).exp() as f32,
            er_s: [0.0; 2],
            pre,
            lines,
            pos: [0; NL],
            fs,
            high_decay_ratio: profile.high_decay_ratio,
            g: [0.0; NL],
            b: [0.0; NL],
            lp: [0.0; NL],
            diffusers,
            late_eq,
            late_gain: 1.0,
            quiet_hold,
            tail: 0,
            quiet: true,
        };
        room.set_decay(profile.decay);
        room
    }

    /// Low-band RT60 in seconds. Preserve the calibrated high/low decay ratio.
    pub fn set_decay(&mut self, seconds: f64) {
        let wc = std::f64::consts::TAU * 4000.0 / self.fs;
        for i in 0..NL {
            let log_gain = -3.0 * self.lines[i].len() as f64 / (self.fs * seconds);
            let lo = 10f64.powf(log_gain);
            let hi = 10f64.powf(log_gain / self.high_decay_ratio);
            let rho2 = (hi / lo).powi(2);
            let k = 1.0 - rho2 * wc.cos();
            self.g[i] = lo as f32;
            self.b[i] = ((1.0 - rho2) / (k + (k*k - (1.0-rho2).powi(2)).max(0.0).sqrt())) as f32;
        }
    }

    pub fn reset(&mut self) {
        for b in self.bufs.iter_mut() {
            b.fill(0.0);
        }
        for l in self.lines.iter_mut() {
            l.fill(0.0);
        }
        self.lp = [0.0; NL];
        for stage in self.diffusers.iter_mut().flatten() {
            stage.delay.fill(0.0);
            stage.head = 0;
        }
        self.late_eq.reset();
        self.er_s = [0.0; 2];
        self.wpos = 0;
        self.pos = [0; NL];
        self.tail = 0;
        self.quiet = true;
    }

    /// Feedback delay network (Hadamard mixing, frequency dependent decay).
    #[inline]
    fn late(&mut self, x: [f32; NF]) -> (f32, f32) {
        let mut u = [0.0f32; NL];
        for i in 0..NL {
            let y = self.lines[i][self.pos[i]];
            self.lp[i] = (1.0 - self.b[i]) * y + self.b[i] * self.lp[i] + 1.0e-20;
            u[i] = self.g[i] * self.lp[i];
        }
        let (l, r) = (u[0] - u[2] + u[4] - u[6], u[1] - u[3] + u[5] - u[7]);
        // 8x8 Hadamard transform
        let mut h = 1;
        while h < NL {
            let mut i = 0;
            while i < NL {
                for j in i..i + h {
                    let (a, c) = (u[j], u[j + h]);
                    u[j] = a + c;
                    u[j + h] = a - c;
                }
                i += 2 * h;
            }
            h *= 2;
        }
        const S: f32 = 0.353_553_4; // 1 / sqrt(8)
        const SIGN: [f32; NL] = [1.0, 1.0, -1.0, -1.0, 1.0, 1.0, -1.0, -1.0];
        for i in 0..NL {
            self.lines[i][self.pos[i]] = S * u[i] + SIGN[i] * x[i % NF];
            self.pos[i] += 1;
            if self.pos[i] == self.lines[i].len() {
                self.pos[i] = 0;
            }
        }
        (l, r)
    }

    /// Shape only the late field, after the network's level calibration.
    #[inline]
    fn diffuse(&mut self, left: f32, right: f32) -> [f32; 2] {
        let mut stereo = self.late_eq.process(left, right);
        for (channel, stages) in stereo.iter_mut().zip(&mut self.diffusers) {
            for stage in stages {
                *channel = stage.step(*channel);
            }
        }
        stereo
    }

    /// Write the room's contribution from the directional feeds to both ears.
    /// `audience` crossfades the early paths between the two listener positions.
    pub fn process(&mut self, x: &[[f32; CHUNK]; NF], n: usize, audience: f32,
        wl: &mut [f32; CHUNK], wr: &mut [f32; CHUNK]) {
        let (w, size) = (self.wpos, self.mask + 1);
        let audience = audience.clamp(0.0, 1.0);
        let first = n.min(size - w);
        for d in 0..NF {
            self.bufs[d][w..w + first].copy_from_slice(&x[d][..first]);
            self.bufs[d][..n - first].copy_from_slice(&x[d][first..n]);
        }
        // early reflections
        let mut er = [[0.0f32; CHUNK]; 2];
        for (paths, blend) in self.taps.iter().zip([1.0 - audience, audience]) {
            if blend == 0.0 {
                continue;
            }
            for (output, paths) in er.iter_mut().zip(paths) {
                for tap in paths {
                    let buf = &self.bufs[tap.direction];
                    for (extra, gain) in tap.gains.into_iter().enumerate() {
                        let start = (w + size - tap.delay - extra) & self.mask;
                        let first = n.min(size - start);
                        axpy(&mut output[..first], blend * gain, &buf[start..start + first]);
                        axpy(&mut output[first..n], blend * gain, &buf[..n - first]);
                    }
                }
            }
        }
        for (channel, state) in er.iter_mut().zip(&mut self.er_s) {
            let mut s = *state;
            for y in channel[..n].iter_mut() {
                s = *y + self.er_c * (s - *y);
                *y = s;
            }
            *state = s;
        }
        // reverberation
        let late_gain = self.late_gain * (1.0 + 0.36 * audience);
        let mut peak = 0.0_f32;
        for t in 0..n {
            let p = (w + t + size - self.pre) & self.mask;
            let (ll, lr) = self.late(std::array::from_fn(|d| self.bufs[d][p]));
            let [ll, lr] = self.diffuse(ll, lr);
            wl[t] = er[0][t] + late_gain * ll;
            wr[t] = er[1][t] + late_gain * lr;
            peak = peak.max(wl[t].abs()).max(wr[t].abs());
        }
        self.wpos = (w + n) & self.mask;
        if peak > 1e-7 || x.iter().any(|feed| feed[..n].iter().any(|v| v.abs() > 1e-7)) {
            self.tail = self.quiet_hold;
        } else {
            self.tail = self.tail.saturating_sub(n);
        }
        self.quiet = self.tail == 0;
    }
}

fn build_reflections(fs: f64, seat: usize, profile: &RoomProfile) -> [Vec<Reflection>; 2] {
    let into_room = |point: [f64; 3]| std::array::from_fn(|axis| point[axis] + profile.origin[axis]);
    let source = into_room(BOARD_SOURCES[1]);
    // Use the same time origin as the cabinet and lid paths for this seat.
    let direct = direct_origin(seat);
    LISTENER_EARS[seat].map(|ear| {
        let listener = into_room(ear);
        let mut paths = Vec::with_capacity(24);
        for x in -2i32..=2 {
            for y in -2i32..=2 {
                for z in -2i32..=2 {
                    let order = x.abs() + y.abs() + z.abs();
                    if !(1..=2).contains(&order) {
                        continue;
                    }
                    let indices = [x, y, z];
                    let point = std::array::from_fn(|axis| image(source[axis], profile.dimensions[axis], indices[axis]));
                    let length = distance(point, listener);
                    let samples = ((length - direct) * fs / AIR_SPEED).max(1.0);
                    let gain = (EARLY_REFERENCE / length) * indices.iter().zip(profile.surfaces)
                        .map(|(&index, [low, high])| match index {
                            -2 | 2 => low * high,
                            -1 => low,
                            1 => high,
                            _ => 1.0,
                        }).product::<f64>();
                    let fraction = samples.fract();
                    paths.push(Reflection {
                        delay: samples as usize,
                        gains: [(gain * (1.0 - fraction)) as f32, (gain * fraction) as f32],
                        // Keep using the soundboard's existing directional feeds.
                        direction: (7 * x + 3 * y + 5 * z).rem_euclid(NF as i32) as usize,
                    });
                }
            }
        }
        paths
    })
}

/// Coordinate of the image source of order `i` along one axis of length `len`.
fn image(x: f64, len: f64, i: i32) -> f64 {
    if i % 2 == 0 {
        i as f64 * len + x
    } else {
        (i + 1) as f64 * len - x
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diffuse_return_spreads_arrivals_and_lifts_only_the_presence_band() {
        for fs in [44_100.0, 48_000.0, 96_000.0] {
            let mut room = Room::build(fs, &PROFILES[0]);
            let mut response = vec![room.diffuse(1.0, 1.0)];
            response.extend((1..(0.15 * fs) as usize).map(|_| room.diffuse(0.0, 0.0)));
            assert!(response.iter().any(|[l, r]| (l - r).abs() > 0.05));
            for ear in 0..2 {
                let gain_db = |hz: f64| {
                    let mut re = 0.0;
                    let mut im = 0.0;
                    for (i, frame) in response.iter().enumerate() {
                        let phase = std::f64::consts::TAU * hz * i as f64 / fs;
                        let (sin, cos) = phase.sin_cos();
                        re += f64::from(frame[ear]) * cos;
                        im += f64::from(frame[ear]) * sin;
                    }
                    10.0 * (re * re + im * im).log10()
                };
                assert!(gain_db(120.0).abs() < 0.1);
                assert!((3.0..4.0).contains(&gain_db(2_100.0)));
                assert!(gain_db(10_000.0).abs() < 0.5);
                let energy = |frames: &[[f32; 2]]| frames.iter().map(|x| x[ear].powi(2)).sum::<f32>();
                let total = energy(&response);
                assert!(energy(&response[(0.004 * fs) as usize..]) > 0.6 * total);
                assert!(energy(&response[(0.080 * fs) as usize..]) < 1e-5 * total);
            }
            room.diffuse(1.0, -1.0);
            room.reset();
            for _ in 0..(fs * 0.01) as usize {
                assert_eq!(room.diffuse(0.0, 0.0), [0.0; 2]);
            }
        }
    }

    #[test]
    fn hall_profiles_change_arrivals_and_switch_without_leaving_old_state() {
        let mut reverb = RoomReverb::new(48_000.0);
        let input = [[1.0; CHUNK]; NF];
        let silence = [[0.0; CHUNK]; NF];
        let (mut left, mut right) = ([0.0; CHUNK], [0.0; CHUNK]);
        let signature = |room: &Room| {
            (room.taps[0][0][0].delay, room.lines[0].len(), room.g[0], room.b[0])
        };
        for i in 0..PROFILES.len() {
            for other in &reverb.rooms[..i] {
                assert_ne!(signature(&reverb.rooms[i]), signature(other));
            }
        }
        reverb.process(&input, CHUNK, 0.5, &mut left, &mut right);
        for (index, blocks) in [(1, 5), (2, 3), (3, 80)] {
            reverb.select(index);
            for _ in 0..blocks {
                reverb.process(&silence, CHUNK, 0.5, &mut left, &mut right);
                assert!((reverb.mix.iter().sum::<f32>() - 1.0).abs() < 1e-5);
                assert!(left.iter().chain(&right).all(|x| x.is_finite()));
            }
        }
        assert_eq!(reverb.mix, [0.0, 0.0, 0.0, 1.0]);
        assert!(reverb.rooms[..3].iter().all(|room| room.quiet));
    }

    #[test]
    fn changing_decay_changes_the_late_impulse_tail() {
        let tail = |seconds: f64| {
            let fs = 48_000.0;
            let mut room = Room::new(fs, &PROFILES[0]);
            room.set_decay(seconds);
            let mut energy = 0.0;
            for i in 0..48_000 {
                let (l, r) = room.late([if i == 0 { 1.0 } else { 0.0 }; NF]);
                if i > 24_000 { energy += f64::from(l*l + r*r); }
            }
            energy
        };
        assert!(tail(2.5) > 100.0 * tail(0.5));
    }

    #[test]
    fn listener_positions_change_early_arrivals_and_blend_into_one_tail() {
        for fs in [44_100.0, 48_000.0, 96_000.0] {
            let mut room = Room::build(fs, &PROFILES[0]);
            let mut impulse = |seat| {
                room.reset();
                let frames = (0.15 * fs) as usize;
                let mut response = Vec::with_capacity(frames);
                let input = std::array::from_fn(|feed| {
                    let mut signal = [0.0; CHUNK];
                    signal[0] = 1.0 - 0.13 * feed as f32;
                    signal
                });
                let zero = [[0.0; CHUNK]; NF];
                for offset in (0..frames).step_by(CHUNK) {
                    let len = CHUNK.min(frames - offset);
                    let (mut left, mut right) = ([0.0; CHUNK], [0.0; CHUNK]);
                    room.process(if offset == 0 { &input } else { &zero }, len, seat, &mut left, &mut right);
                    assert!(!room.quiet);
                    response.extend((0..len).map(|i| [left[i], right[i]]));
                }
                response
            };
            let player = impulse(0.0);
            let audience = impulse(1.0);
            let middle = impulse(0.5);
            let onset = |samples: &[[f32; 2]]| {
                samples.iter().position(|pair| pair.iter().any(|value| value.abs() > 1e-6)).unwrap()
            };
            let minimum_difference = (0.0009 * fs) as usize;
            assert!(onset(&audience) + minimum_difference < onset(&player));
            for response in [&player, &audience] {
                assert!(response[..(0.019 * fs) as usize].iter().any(|[l, r]| (l - r).abs() > 1e-3));
            }
            for ((player, audience), blended) in player.iter().zip(audience).zip(middle) {
                for ear in 0..2 {
                    assert!((blended[ear] - 0.5 * (player[ear] + audience[ear])).abs() < 2e-6);
                }
            }
            room.reset();
            assert!(room.quiet);
        }
    }
}
