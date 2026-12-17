//! The strings of four neighbouring keys, computed together.
//!
//! The string model is that of `voice.rs` (two delay lines meeting at the
//! striking point, dispersion allpasses, loss filter, tuning allpass). What
//! this module adds is only how it is laid out and scheduled:
//!
//! * The state of the 12 strings of a bank (3 per key; lane = string * 4 +
//!   key) sits in three vectors of four single-precision values (string
//!   `s` of the four keys), so that every filter step is three SIMD
//!   operations for all of them, instead of 12 scalar double-precision ones
//!   scattered over the heap.
//! * A bank runs several samples in a row (`phase_a`) before the bridge is
//!   solved for them. That is exact: what a string sends to the bridge at
//!   sample `n` depends on the bridge motion only up to sample `n - nr`
//!   (`nr`: its round trip striking point -> bridge -> striking point), so a
//!   bank can run ahead by the shortest `nr` of its strings (`blk`). The
//!   wave reflected at the bridge is first stored as if the bridge stood
//!   still; `fixup` adds the motion of the bridge once it is known.
//!
//! The delay lines of the four keys of a string vector share one region of
//! the bank's buffer, one row of four values per sample: a sample is
//! written as one vector, and each key reads its own row further back. The
//! lines are windows that slide through the region (write at row `w`, read
//! at `w - d`); at the end of the region the window is moved back to its
//! start. Within a run of samples no index wraps, so the loops need no
//! per-sample bookkeeping.
//!
//! Keys that are not sounding keep an all-zero state, which costs nothing
//! but the arithmetic of their lanes while a neighbour in the bank sounds.
//! (Giving every struck key a vector of its own instead, lane = string, was
//! tried: it costs less for a single chord, but 30 to 40 % more on real
//! pieces, where most banks hold several sounding keys.)

use crate::damper::FeltBank;
use crate::design::*;
use crate::resonators::Resonators;
use crate::simd::F4;
use crate::voice::Voice;

/// Keys per bank.
pub const KPB: usize = 4;
/// Lanes (strings) per bank.
pub const L: usize = KPB * MAX_STRINGS;
/// Longest run of samples the engine processes in one piece.
pub const CHUNK: usize = 32;

/// Room behind a delay line's window before it has to be moved back (at
/// least; a long line gets its own length).
const SLACK: usize = 4 * CHUNK;

/// Added to every wave reflected at the bridge: keeps the single-precision
/// state of a string that is left to ring for minutes out of the denormal
/// range (which is very slow on x86). 320 dB below a soft note.
const BIAS: f32 = 1.0e-16;

/// One value per string: `[string][key]`.
type V = [F4; MAX_STRINGS];
/// One value per key.
type K = F4;

/// Sums of a chunk that the banks add to (per sample). Each bank adds one
/// lane per key; the sum over the four lanes is what counts.
pub struct Acc {
    /// Waves arriving at the bridge points: `sum c Z w a` [N].
    pub s: [[F4; NZONES]; CHUNK],
    /// Longitudinal string force on the bridge points [N].
    pub fl: [[f64; NZONES]; CHUNK],
    /// Felt contact transmitted to the case, summed over sounding hammers.
    pub felt: [f32; CHUNK],
    pub stops: [f32; CHUNK],
    /// Drive for the stereo radiation of closing damper felt.
    pub damper_rub: [[F4; 2]; CHUNK],
    pub damper_landing: [F4; CHUNK],
    /// Direct radiation of the strings (left, right) and the strings' tone
    /// as fed to the room.
    pub out: [[F4; 3]; CHUNK],
    pub duplex: [[F4; 2]; CHUNK],
}

impl Acc {
    pub fn new() -> Acc {
        Acc { s: [[F4::zero(); NZONES]; CHUNK], fl: [[0.0; NZONES]; CHUNK],
            felt: [0.0; CHUNK], stops: [0.0; CHUNK], damper_landing: [F4::zero(); CHUNK],
            out: [[F4::zero(); 3]; CHUNK],
            duplex: [[F4::zero(); 2]; CHUNK], damper_rub: [[F4::zero(); 2]; CHUNK] }
    }

    pub fn clear(&mut self, len: usize) {
        self.s[..len].fill([F4::zero(); NZONES]);
        self.fl[..len].fill([0.0; NZONES]);
        self.felt[..len].fill(0.0);
        self.stops[..len].fill(0.0);
        self.damper_rub[..len].fill([F4::zero(); 2]);
        self.damper_landing[..len].fill(F4::zero());
        self.out[..len].fill([F4::zero(); 3]);
        self.duplex[..len].fill([F4::zero(); 2]);
    }
}

/// Bridge zones a bank's keys may be coupled to.
const ZSPAN: usize = 4;

/// What one string needs in the audio loop (designed in `Voice::new`).
#[derive(Clone, Debug, Default)]
pub struct StringDesign {
    /// Round trips striking point -> agraffe / -> bridge [samples].
    pub nl: usize,
    pub nr: usize,
    /// `m_ap` identical first-order allpasses with coefficient `a_ap`.
    pub m_ap: usize,
    pub a_ap: f64,
    /// Second-order allpass sections (b0, b1).
    pub bq: Vec<[f64; 2]>,
    /// One-pole loss filter: gain (times 1 - pole) and pole.
    pub loss_g: f64,
    pub loss_p: f64,
    /// Tuning allpass.
    pub eta: f64,
    /// Bridge delay (including the allpass) and angular frequency at each end
    /// of the fine detune knob, calculated for this dispersion design.
    pub trim_delay: [f64; 2],
    pub trim_omega: [f64; 2],
    /// Projection of the bridge velocity on this string / polarisation.
    pub w: f64,
}

impl StringDesign {
    pub(crate) fn bridge_tuning(&self, trim: f64) -> (usize, f64) {
        if trim == 0.0 || self.trim_omega[0] == self.trim_omega[1] {
            return (self.nr, self.eta);
        }
        let between = |[a, b]: [f64; 2]| a + (b - a) * trim;
        let delay = between(self.trim_delay);
        let nr = (delay - 0.5).floor().max(1.0);
        (nr as usize, fractional_tuning(delay - nr, between(self.trim_omega)))
    }

    fn tuned_loop(&self, pitch: f64, trim: f64, front: EndReflection, strike_shift: f64) -> (LoopDesign, f64) {
        let [base, detuned] = self.trim_omega;
        if pitch == 1.0 {
            let (nr, eta) = self.bridge_tuning(trim);
            let omega = base + (detuned - base) * trim;
            return relocate_strike(LoopDesign { nl: self.nl, nr, eta }, omega, strike_shift);
        }

        let omega = base * pitch * (detuned / base).powf(trim);
        let (sin, cos) = omega.sin_cos();
        let (sin2, cos2) = (2.0 * omega).sin_cos();
        let mut phase = self.m_ap as f64 * ap_phase(self.a_ap, omega);
        for &[b0, b1] in &self.bq {
            // Each all-pass numerator is the reversed denominator.
            phase += 2.0 * omega - 2.0 * (b1 * sin + b0 * sin2).atan2(1.0 + b1 * cos + b0 * cos2);
        }
        phase += loss_phase(self.loss_p, omega) + front.phase(omega);
        let delay = (std::f64::consts::TAU - phase) / omega;
        let integer = (delay - 0.5).floor().max(2.0) as usize;
        let nl = ((self.nl as f64 / pitch).round() as usize).clamp(1, integer - 1);
        let eta = fractional_tuning(delay - integer as f64, omega);
        relocate_strike(LoopDesign { nl, nr: integer - nl, eta }, omega, strike_shift)
    }
}

/// Split the round trip at the new hammer position while preserving its
/// phase at the fundamental. Each side keeps at least one sample of delay.
fn relocate_strike(design: LoopDesign, omega: f64, shift: f64) -> (LoopDesign, f64) {
    if shift == 0.0 {
        return (design, 1.0);
    }
    let total = (design.nl + design.nr) as f64 + ap_phase(design.eta, omega) / omega;
    let period = std::f64::consts::TAU / omega;
    let left = (design.nl as f64 + shift * period).clamp(1.0, (total - 1.5).max(1.0));
    if (left - design.nl as f64).abs() < 0.001 {
        return (design, 1.0);
    }
    let nl = (left - 0.5).floor().max(1.0) as usize;
    let fraction = left - nl as f64;
    let front_eta = if fraction < 0.001 { 1.0 } else { fractional_tuning(fraction, omega) };
    // Use the realized front delay so rounding close to bypass does not
    // disturb the fundamental's tuning.
    let right = total - nl as f64 - ap_phase(front_eta, omega) / omega;
    let nr = (right - 0.5).floor().max(1.0) as usize;
    let eta = fractional_tuning(right - nr as f64, omega);
    (LoopDesign { nl, nr, eta }, front_eta)
}

#[repr(C, align(64))]
pub struct Bank {
    // dispersion: first-order sections, then second-order ones; lanes with
    // fewer sections hold the identity (a = 1 resp. b0 = 1, b1 = 0)
    nap: usize,
    nbq: usize,
    ap_a: [V; MAX_AP],
    ap_s: [V; MAX_AP],
    front_low: V,
    front_lp: K,
    front_mix: K,
    front_eta: V,
    front_frac: V,
    duplex: [Resonators; 2],
    string_pan: [K; 2],
    bq0: [V; MAX_BQ],
    bq1: [V; MAX_BQ],
    bs1: [V; MAX_BQ],
    bs2: [V; MAX_BQ],
    loss_g: V,
    loss_p: V,
    loss_s: V,
    damper_low: V,
    damper_low_coefficient: K,
    damper_felt: FeltBank,
    damper_pan: [K; 2],
    release_modes: [Resonators; 3],
    release_active: [bool; KPB],
    release_gain: K,
    eta: V,
    tension: K,
    tension_target: K,
    tension_limit: [f32; KPB],
    frac_s: V,
    w: V,
    /// `-w` per lane.
    wn: [f32; L],
    // per key: damper, impedance, band-pass of the direct radiation
    dg: K,
    dg_tgt: K,
    dg_coef: K,
    damper_close_coef: K,
    released: K,
    passive_gain: K,
    dt: f64,
    decay: K,
    decay_target: K,
    z: K,
    hp_c: K,
    hp_s: K,
    lp_c: K,
    lp_s: K,
    /// Left / right gain of the direct radiation.
    gl: K,
    gr: K,
    /// Slewed onset pickup for the band-limited bridge wave.
    attack_pickup: K,
    attack_target: K,
    attack_slew: K,
    /// Additional close radiation from notes held open by a pedal.
    tail_pickup: K,
    tail_target: K,
    tail_slew: K,
    tail_rise: f32,
    tail_fall: f32,
    /// Opposed motion at the outer pins of a two- or three-string unison.
    rocking_gain: K,
    rocking_body: K,
    rocking_pole: K,
    rocking_delay: K,
    rocking_state: K,
    e_acc: K,
    /// Coupling of the keys to the bridge zones `zb .. zb + ZSPAN`, and the
    /// values it was made from.
    zb: usize,
    wz: [K; ZSPAN],
    sc: [[f64; 2]; KPB],
    /// Delay lines: per string vector the agraffe side (`2 s`) and the
    /// bridge side (`2 s + 1`) of its four keys.
    lines: [Lines; 2 * MAX_STRINGS],
    /// Samples computed so far (modulo 2^32).
    pos: u32,
    /// Samples that still fit into every region before a window has to be
    /// moved back (a lower bound).
    room: u32,
    buf: Vec<f32>,
    /// Strings in use per key, and string vectors reserved in this bank.
    n_wg: [usize; KPB],
    ns: usize,
    /// Per key: dispersion sections and shortest bridge-side round trip of
    /// the strings as installed.
    kap: [usize; KPB],
    kbq: [usize; KPB],
    kblk: [usize; KPB],
    applied_tuning: [(f64, f64, f64); KPB],
    fractional_strike: [bool; KPB],
    /// Samples the bank may run ahead of the bridge.
    pub blk: usize,
    pub active: [bool; KPB],
    pub n_active: usize,
    /// Keys whose longitudinal force is computed in this chunk.
    pub long_on: [bool; KPB],
    /// Bridge wave `Z sum(w a)` of each key, per sample of the chunk.
    pub xk: [[f32; KPB]; CHUNK],
    /// Samples of the chunk done by `phase_a` / by `fixup`.
    pub a_done: usize,
    pub b_done: usize,
    /// Work space of `fixup`: bridge velocity at each key.
    vb: [[f32; CHUNK]; KPB],
}

/// The delay lines of the four keys of one string vector on one side of
/// the striking point: rows of four values in the bank's buffer.
#[derive(Clone, Copy, Default)]
struct Lines {
    /// First value of the region, and its size in rows.
    beg: u32,
    cap: u32,
    /// Delay of each key [rows].
    del: [u32; KPB],
    /// Row to be written next, counted from the bank's `pos` (modulo 2^32).
    w: u32,
    /// Where key `k` reads, in values relative to the row being written:
    /// `k - 4 del[k]`.
    off: [i32; KPB],
}

impl Lines {
    fn set_delay(&mut self, k: usize, d: usize) {
        assert!(d >= 1 && d + SLACK <= self.cap as usize, "delay line too short");
        self.del[k] = d as u32;
        self.off[k] = k as i32 - (KPB * d) as i32;
    }

    /// Value index of row `w + pos`.
    #[inline(always)]
    fn row(&self, pos: u32) -> usize {
        self.beg as usize + KPB * self.w.wrapping_add(pos) as usize
    }
}

/// The contents of one delay line, oldest sample first.
pub struct Line<'a> {
    buf: &'a [f32],
    first: usize,
    pub len: usize,
}

impl Line<'_> {
    #[inline(always)]
    pub fn get(&self, i: usize) -> f32 {
        debug_assert!(i < self.len);
        self.buf[self.first + KPB * i]
    }
}

impl Bank {
    /// A bank for keys whose strings have at most the given round trip
    /// lengths [samples] (`periods[key]`, 0: no key).
    pub fn new(fs: f64, periods: [usize; KPB], n_wg: [usize; KPB]) -> Bank {
        let ns = n_wg.iter().copied().max().unwrap_or(0);
        let longest = periods.iter().copied().max().unwrap_or(0);
        let mut lines = [Lines::default(); 2 * MAX_STRINGS];
        let mut at = 0u32;
        for (g, ln) in lines.iter_mut().enumerate() {
            // The adjustable strike position stays within the first quarter.
            let d = if g / 2 >= ns { 1 } else if g % 2 == 0 { longest / 4 + 8 } else { longest + 8 };
            ln.beg = at;
            ln.cap = (d + d.max(SLACK)) as u32;
            at += KPB as u32 * ln.cap;
            for k in 0..KPB {
                ln.set_delay(k, 1);
            }
            ln.w = 1;
        }
        let one = [F4::splat(1.0); MAX_STRINGS];
        let zero = [F4::zero(); MAX_STRINGS];
        Bank {
            nap: 0,
            nbq: 0,
            ap_a: [one; MAX_AP],
            ap_s: [zero; MAX_AP],
            front_low: zero,
            front_lp: F4::zero(),
            front_mix: F4::zero(),
            front_eta: one,
            front_frac: zero,
            duplex: [Resonators::new(), Resonators::new()],
            string_pan: [F4::zero(); 2],
            bq0: [one; MAX_BQ],
            bq1: [zero; MAX_BQ],
            bs1: [zero; MAX_BQ],
            bs2: [zero; MAX_BQ],
            loss_g: zero,
            loss_p: zero,
            loss_s: zero,
            damper_low: zero,
            damper_low_coefficient: F4::zero(),
            damper_felt: FeltBank::new(),
            damper_pan: [F4::zero(); 2],
            release_modes: std::array::from_fn(|_| Resonators::new()),
            release_active: [false; KPB],
            release_gain: F4::zero(),
            eta: zero,
            tension: F4::zero(),
            tension_target: F4::zero(),
            tension_limit: [0.0; KPB],
            frac_s: zero,
            w: zero,
            wn: [0.0; L],
            dg: F4::splat(1.0),
            dg_tgt: F4::splat(1.0),
            dg_coef: F4::splat((1.0 - (-1.0 / (0.004 * fs)).exp()) as f32),
            damper_close_coef: F4::zero(),
            released: F4::zero(),
            passive_gain: F4::splat(1.0),
            dt: 1.0 / fs,
            decay: F4::splat(1.0),
            decay_target: F4::splat(1.0),
            z: F4::zero(),
            hp_c: F4::zero(),
            hp_s: F4::zero(),
            lp_c: F4::zero(),
            lp_s: F4::zero(),
            gl: F4::zero(),
            gr: F4::zero(),
            attack_pickup: F4::zero(),
            attack_target: F4::zero(),
            attack_slew: F4::splat(-(-1.0 / (0.002 * fs)).exp_m1() as f32),
            tail_pickup: F4::zero(),
            tail_target: F4::zero(),
            tail_slew: F4::zero(),
            tail_rise: -(-1.0 / (0.038 * fs)).exp_m1() as f32,
            tail_fall: -(-1.0 / (0.006 * fs)).exp_m1() as f32,
            rocking_gain: F4::zero(),
            rocking_body: F4::zero(),
            rocking_pole: F4::zero(),
            rocking_delay: F4::zero(),
            rocking_state: F4::zero(),
            e_acc: F4::zero(),
            zb: 0,
            wz: [F4::zero(); ZSPAN],
            sc: [[0.0; 2]; KPB],
            lines,
            pos: 0,
            room: 0,
            buf: vec![0.0; at as usize],
            n_wg,
            ns,
            kap: [0; KPB],
            kbq: [0; KPB],
            kblk: [CHUNK; KPB],
            applied_tuning: [(1.0, 0.0, 0.0); KPB],
            fractional_strike: [false; KPB],
            blk: CHUNK,
            active: [false; KPB],
            n_active: 0,
            long_on: [false; KPB],
            xk: [[0.0; KPB]; CHUNK],
            a_done: 0,
            b_done: 0,
            vb: [[0.0; CHUNK]; KPB],
        }
    }

    /// Put the strings of `v` into slot `k` (silent, damper as `v` has it):
    /// its full design, or the one for strings that only ring along.
    pub fn install(&mut self, k: usize, v: &Voice, light: bool) {
        let strings = if light { &v.light } else { &v.strings };
        assert!(strings.len() <= self.ns);
        self.n_wg[k] = strings.len();
        let (mut nap, mut nbq, mut blk) = (0, 0, CHUNK);
        for (s, d) in strings.iter().enumerate() {
            assert!(d.m_ap <= MAX_AP && d.bq.len() <= MAX_BQ);
            self.lines[2 * s].set_delay(k, d.nl);
            self.lines[2 * s + 1].set_delay(k, d.nr);
            for i in 0..MAX_AP {
                self.ap_a[i][s].set(k, if i < d.m_ap { d.a_ap as f32 } else { 1.0 });
            }
            for i in 0..MAX_BQ {
                let q = d.bq.get(i).copied().unwrap_or([1.0, 0.0]);
                self.bq0[i][s].set(k, q[0] as f32);
                self.bq1[i][s].set(k, q[1] as f32);
            }
            self.loss_g[s].set(k, d.loss_g as f32);
            self.loss_p[s].set(k, d.loss_p as f32);
            self.eta[s].set(k, d.eta as f32);
            self.front_eta[s].set(k, 1.0);
            self.w[s].set(k, d.w as f32);
            self.wn[s * KPB + k] = -d.w as f32;
            nap = nap.max(d.m_ap);
            nbq = nbq.max(d.bq.len());
            blk = blk.min(d.nr);
        }
        for s in strings.len()..self.ns {
            self.lines[2 * s].set_delay(k, 1);
            self.lines[2 * s + 1].set_delay(k, 1);
            self.loss_g[s].set(k, 0.0);
            self.loss_p[s].set(k, 0.0);
            self.w[s].set(k, 0.0);
            self.wn[s * KPB + k] = 0.0;
        }
        self.z.set(k, v.z as f32);
        self.front_lp.set(k, (1.0 - v.front_reflection.pole) as f32);
        self.front_mix.set(k, v.front_reflection.mix as f32);
        for (resonator, design) in self.duplex.iter_mut().zip(v.duplex) {
            resonator.set(k, design);
        }
        for (gain, pan) in self.string_pan.iter_mut().zip(v.pan) {
            gain.set(k, pan as f32);
        }
        self.hp_c.set(k, v.direct_hp_c as f32);
        self.rocking_gain.set(k, (v.key.rocking_pickup * v.key.z) as f32);
        // Near the first treble beat, some bridge rocking radiates through
        // the board to both ears, even when the common string wave cancels.
        let body = interp(v.key.midi as f64, &[(72.0, 0.0), (79.0, 1.35),
            (84.0, 1.60), (91.0, 0.0)], false);
        self.rocking_body.set(k, body as f32);
        // First-order all-pass: a quarter cycle of lag at the fundamental
        // for the indirect path, without adding loss to the string loop.
        let t = (std::f64::consts::PI * v.key.f1 * self.dt).tan();
        self.rocking_pole.set(k, ((t - 1.0) / (t + 1.0)) as f32);
        self.damper_low_coefficient.set(k, v.damper_low_coefficient);
        self.damper_felt.install(k, &v.key, self.dt, v.damper_seated_loss);
        self.tune_release(k, v, 1.0);
        let pan = 0.85 * (v.key.bridge_pos - 0.5);
        self.damper_pan[0].set(k, (0.5 * (1.0 - pan)).sqrt() as f32);
        self.damper_pan[1].set(k, (0.5 * (1.0 + pan)).sqrt() as f32);
        self.update_tension_limit(k);
        self.sync(k, v);
        self.clear_key(k);
        self.applied_tuning[k] = (1.0, 0.0, 0.0);
        self.fractional_strike[k] = false;
        self.room = 0;
        // section counts and look-ahead of the bank as a whole
        (self.kap[k], self.kbq[k], self.kblk[k]) = (nap, nbq, blk);
        self.nap = self.kap.iter().copied().max().unwrap();
        self.nbq = self.kbq.iter().copied().max().unwrap();
        self.blk = self.kblk.iter().copied().min().unwrap().max(1);
    }

    fn tune_release(&mut self, k: usize, voice: &Voice, pitch: f64) {
        let modes = crate::damper::release_modes(&voice.key, self.dt.recip(), pitch);
        for (resonator, mode) in self.release_modes.iter_mut().zip(modes) {
            resonator.set(k, mode);
        }
    }

    pub(crate) fn tune_strings(&mut self, k: usize, voice: &Voice, pitch: f64, trim: f64, strike_shift: f64) {
        let trim = if voice.key.n_struck == 1 { 0.0 } else { trim };
        let tuning = (pitch, trim, strike_shift);
        let previous = self.applied_tuning[k];
        if previous == tuning {
            return;
        }
        let strings = if voice.is_light { &voice.light } else { &voice.strings };
        let mut shortest = CHUNK;
        let mut moved = false;
        self.fractional_strike[k] = false;
        for (s, design) in strings.iter().enumerate() {
            let (LoopDesign { nl, nr, eta }, front_eta) =
                design.tuned_loop(pitch, trim, voice.front_reflection, strike_shift);
            let front_eta = front_eta as f32;
            moved |= self.lines[2 * s].del[k] != nl as u32 || self.front_eta[s].get(k) != front_eta;
            self.lines[2 * s].set_delay(k, nl);
            self.lines[2 * s + 1].set_delay(k, nr);
            self.eta[s].set(k, eta as f32);
            self.front_eta[s].set(k, front_eta);
            self.fractional_strike[k] |= front_eta != 1.0;
            shortest = shortest.min(nr);
        }
        self.update_tension_limit(k);
        self.kblk[k] = shortest;
        self.blk = *self.kblk.iter().min().unwrap();
        self.applied_tuning[k] = tuning;
        self.room = 0;
        if pitch != previous.0 {
            self.tune_release(k, voice, pitch);
            let segments = crate::duplex::segments(&voice.key, 1.0 / self.dt, pitch);
            for (resonator, segment) in self.duplex.iter_mut().zip(segments) {
                resonator.set(k, segment);
            }
        }
        if pitch != previous.0 || (strike_shift != previous.2 && moved) || !self.active[k] {
            self.clear_key(k);
        }
    }

    // Use the installed allpasses, including tuning and strike-point changes.
    // A common bound keeps every string stable without widening the unison.
    fn update_tension_limit(&mut self, k: usize) {
        let mut limit = 0.25_f32;
        for eta in &self.eta[..self.n_wg[k]] {
            let a = eta.get(k);
            let slope = 0.5 * (1.0 + a).powi(2);
            limit = limit.min((0.98 - a).max(0.0) / slope.max(1e-6));
        }
        self.tension_limit[k] = limit;
        let current = self.tension.get(k).min(limit);
        self.tension.set(k, current);
    }

    pub(crate) fn pitch_matches(&self, k: usize, pitch: f64) -> bool {
        self.applied_tuning[k].0 == pitch
    }

    pub(crate) fn sync_tail(&mut self, k: usize, v: &Voice, gain: f32, resonance: f32) {
        // A re-strike stops the drive, but lets the existing modes ring out.
        let driving = resonance > 0.0 && v.released_strike() && v.key.damper_shape.is_some() && v.damp_target < 1.0;
        if self.release_active[k] && !driving && !self.release_ringing(k) {
            for mode in &mut self.release_modes {
                mode.clear(k);
            }
            self.release_active[k] = false;
        }
        self.release_active[k] |= driving;
        self.release_gain.set(k, if driving { resonance } else { 0.0 });
        self.tail_target.set(k, gain);
        self.tail_slew.set(k, if v.held { self.tail_fall } else { self.tail_rise });
        // Settle to exact bypass once the fade is inaudible.
        if gain == 0.0 && self.tail_pickup.get(k) < 1.0e-6 {
            self.tail_pickup.set(k, 0.0);
        }
    }

    /// Take over what the engine may have changed on the key since the last
    /// chunk: damper position, level of the direct radiation.
    #[inline]
    pub fn sync(&mut self, k: usize, v: &Voice) {
        self.passive_gain.set(k, v.passive_gain);
        self.dg_tgt.set(k, v.damp_target as f32);
        self.released.set(k, if v.released_strike() { 1.0 } else { 0.0 });
        self.tension_target.set(k, v.tension_delay_reduction().min(self.tension_limit[k]));
        self.damper_close_coef.set(k, if v.damp_target as f32 >= self.dg.get(k) {
            self.dg_coef.get(k)
        } else {
            v.damper_close_coefficient
        });
        self.decay_target.set(k, v.string_decay());
        self.lp_c.set(k, v.direct_low_pass() as f32);
        self.gl.set(k, (v.pan[0] * v.direct_g) as f32);
        self.gr.set(k, (v.pan[1] * v.direct_g) as f32);
        let attack = v.direct_attack_pickup();
        self.attack_target.set(k, attack);
        if attack == 0.0 && self.attack_pickup.get(k) < 1.0e-6 {
            self.attack_pickup.set(k, 0.0);
        }
        if self.sc[k] != v.sc {
            self.sc[k] = v.sc;
            let at = v.zone - self.zb;
            assert!(at + 1 < ZSPAN);
            for j in 0..ZSPAN {
                self.wz[j].set(k, if j == at { v.sc[0] as f32 } else if j == at + 1 { v.sc[1] as f32 } else { 0.0 });
            }
        }
    }

    /// Tell the bank which bridge zones its keys sit on (once, before the
    /// keys are installed).
    pub fn set_zones(&mut self, lowest: usize) {
        self.zb = lowest.min(NZONES - ZSPAN);
    }

    /// Recover displacement at the hammer without integrating velocity over
    /// the lifetime of the note. The front return has opposite polarity, so
    /// only outgoing samples still in the line and its filters contribute.
    pub(crate) fn strike_displacement(&self, k: usize) -> [f64; MAX_STRINGS] {
        let mut displacement = [0.0; MAX_STRINGS];
        let c = f64::from(self.front_lp.get(k));
        let low_weight = f64::from(self.front_mix.get(k)) * (1.0 - c) / c;
        for (s, y) in displacement[..self.n_wg[k]].iter_mut().enumerate() {
            let line = &self.lines[2 * s];
            let end = line.w.wrapping_add(self.pos);
            let start = end.saturating_sub(line.del[k]);
            let mut sum = 0.0;
            for row in start..end {
                sum += f64::from(self.buf[line.beg as usize + KPB * row as usize + k]);
            }
            // For the allpass, state[n+1]-state[n] = (1+eta)*(input-output).
            let fractional = f64::from(self.front_frac[s].get(k)) / (1.0 + f64::from(self.front_eta[s].get(k)));
            *y = self.dt * (sum + fractional + low_weight * f64::from(self.front_low[s].get(k)));
        }
        displacement
    }

    /// Bring the strings of slot `k` to rest.
    pub fn clear_key(&mut self, k: usize) {
        for ln in &self.lines[..2 * self.ns] {
            // (the rows the keys still read; the ones ahead are written first)
            let at = ln.w.wrapping_add(self.pos) as usize;
            let back = at.min(ln.del.iter().copied().max().unwrap() as usize);
            for row in at - back..at {
                self.buf[ln.beg as usize + KPB * row + k] = 0.0;
            }
        }
        for s in 0..MAX_STRINGS {
            self.front_low[s].set(k, 0.0);
            self.front_frac[s].set(k, 0.0);
            for i in 0..MAX_AP {
                self.ap_s[i][s].set(k, 0.0);
            }
            for i in 0..MAX_BQ {
                self.bs1[i][s].set(k, 0.0);
                self.bs2[i][s].set(k, 0.0);
            }
            self.loss_s[s].set(k, 0.0);
            self.damper_low[s].set(k, 0.0);
            self.frac_s[s].set(k, 0.0);
        }
        self.hp_s.set(k, 0.0);
        self.lp_s.set(k, 0.0);
        self.attack_pickup.set(k, 0.0);
        self.attack_target.set(k, 0.0);
        self.tail_pickup.set(k, 0.0);
        self.tail_target.set(k, 0.0);
        self.rocking_state.set(k, 0.0);
        self.rocking_delay.set(k, 0.0);
        self.damper_felt.clear(k);
        self.release_active[k] = false;
        self.release_gain.set(k, 0.0);
        for mode in &mut self.release_modes {
            mode.clear(k);
        }
        for end in &mut self.duplex {
            end.clear(k);
        }
        self.e_acc.set(k, 0.0);
        self.dg.set(k, self.dg_tgt.get(k));
        self.tension.set(k, 0.0);
        self.decay.set(k, self.decay_target.get(k));
        for x in self.xk.iter_mut() {
            x[k] = 0.0;
        }
        // (the windows may have to move before the next sample)
        self.room = 0;
    }

    pub(crate) fn duplex_ringing(&self, key: usize) -> bool {
        self.duplex.iter().any(|end| end.ringing(key))
    }

    pub(crate) fn release_ringing(&self, key: usize) -> bool {
        self.release_modes.iter().any(|mode| mode.ringing(key))
    }

    /// Dispersion sections computed per string (first-order, second-order).
    pub fn sections(&self) -> (usize, usize) {
        (self.nap, self.nbq)
    }

    pub fn set_active(&mut self, k: usize, on: bool) {
        if self.active[k] != on {
            self.active[k] = on;
            self.n_active = self.active.iter().filter(|&&a| a).count();
        }
    }

    /// Sum of the squared bridge waves of key `k` since the last call.
    #[inline]
    pub fn take_energy(&mut self, k: usize) -> f32 {
        let e = self.e_acc.get(k);
        self.e_acc.set(k, 0.0);
        e
    }

    /// Make room for `n` more samples in every delay line: a window that
    /// has reached the end of its region (or does not reach back far enough
    /// in it) is moved to where it has both.
    #[cold]
    fn make_room(&mut self, n: u32) {
        let pos = self.pos;
        let mut room = u32::MAX;
        for ln in self.lines[..2 * self.ns].iter_mut() {
            let longest = ln.del.iter().copied().max().unwrap();
            let mut at = ln.w.wrapping_add(pos);
            if at + n > ln.cap || at < longest {
                // keep what the keys still read: the last `longest` rows
                let keep = longest.min(at);
                let from = ln.beg as usize + KPB * (at - keep) as usize;
                let to = ln.beg as usize + KPB * (longest - keep) as usize;
                self.buf.copy_within(from..from + KPB * keep as usize, to);
                // (a key whose line has just become longer finds silence further back)
                self.buf[ln.beg as usize..to].fill(0.0);
                at = longest;
                ln.w = at.wrapping_sub(pos);
            }
            room = room.min(ln.cap - at);
        }
        self.room = room;
    }

    /// Samples `t0 .. t0 + n` of the chunk (`n <= blk`): string loops,
    /// hammers, and what the keys send to the bridge and radiate directly.
    pub fn phase_a(&mut self, t0: usize, n: usize, voices: &mut [Voice], long_gain: f64, duplex_gain: f32, acc: &mut Acc) {
        debug_assert!(n <= self.blk && t0 + n <= CHUNK && voices.len() == KPB);
        if self.room < n as u32 {
            self.make_room(n as u32);
        }
        self.room -= n as u32;
        if self.ns == 2 {
            self.run::<2>(t0, n, voices, long_gain, duplex_gain, acc);
        } else {
            self.run::<3>(t0, n, voices, long_gain, duplex_gain, acc);
        }
        self.pos = self.pos.wrapping_add(n as u32);
        self.b_done = t0;
        self.a_done = t0 + n;
    }

    /// `phase_a` for a bank with `NS` strings per key.
    #[inline(always)]
    fn run<const NS: usize>(&mut self, t0: usize, n: usize, voices: &mut [Voice], long_gain: f64, duplex_gain: f32, acc: &mut Acc) {
        let (nap, nbq) = (self.nap, self.nbq);
        let mut hammers = voices.iter().any(Voice::hammer_moving);
        let longs = self.long_on.iter().any(|&b| b);
        let shaped_felt = self.damper_felt.has_contact_model();
        let release = self.release_active.iter().any(|&active| active);
        let third_string = F4::from_array(self.n_wg.map(|strings| if strings == 3 { 1.0 } else { 0.0 }));
        let interpolate_strike = self.fractional_strike.iter().any(|&enabled| enabled);
        let closing_felt = shaped_felt && (self.dg - self.dg_tgt).to_array().iter().any(|&gap| gap > 1e-4);
        // value index of the row written in the first sample, per line group
        let rows: [usize; 6] = std::array::from_fn(|g| self.lines[g].row(self.pos));
        for i in 0..n {
            let t = t0 + i;
            let buf = self.buf.as_mut_ptr();
            // waves arriving at the striking point from the bridge / agraffe side
            let mut x = [F4::zero(); NS];
            let mut a = [F4::zero(); NS];
            for s in 0..NS {
                let (ll, lr) = (&self.lines[2 * s], &self.lines[2 * s + 1]);
                // SAFETY: `make_room` keeps the rows `w - del .. w + n` of
                // every line group inside its region of `buf`.
                unsafe {
                    let (pl, pr) = (buf.add(rows[2 * s] + KPB * i) as *const f32, buf.add(rows[2 * s + 1] + KPB * i) as *const f32);
                    x[s] = F4::gather(std::array::from_fn(|k| pr.offset(lr.off[k] as isize)));
                    let mut incident = F4::gather(std::array::from_fn(|k| pl.offset(ll.off[k] as isize)));
                    if interpolate_strike {
                        let eta = self.front_eta[s];
                        let delayed = eta * incident + self.front_frac[s];
                        self.front_frac[s] = incident - eta * delayed;
                        incident = delayed;
                    }
                    self.front_low[s] += self.front_lp * (incident - self.front_low[s]);
                    a[s] = -(incident + self.front_mix * (self.front_low[s] - incident));
                }
            }
            // dispersion
            for i in 0..nap {
                let c = &self.ap_a[i];
                let st = &mut self.ap_s[i];
                for s in 0..NS {
                    let y = c[s] * x[s] + st[s];
                    st[s] = x[s] - c[s] * y;
                    x[s] = y;
                }
            }
            for i in 0..nbq {
                let (b0, b1) = (&self.bq0[i], &self.bq1[i]);
                let (s1, s2) = (&mut self.bs1[i], &mut self.bs2[i]);
                for s in 0..NS {
                    let y = b0[s] * x[s] + s1[s];
                    s1[s] = b1[s] * (x[s] - y) + s2[s];
                    s2[s] = x[s] - b0[s] * y;
                    x[s] = y;
                }
            }
            // loss, tuning, reflection at the bridge end, damper
            let lift_step = (self.dg_tgt - self.dg) * self.damper_close_coef;
            self.dg += lift_step;
            self.decay += (self.decay_target - self.decay) * self.dg_coef;
            self.tension += (self.tension_target - self.tension) * self.dg_coef;
            // Felt contact takes more energy from the upper partials.
            // Blend with a low-pass wave inside the loop, using the same
            // smoothed contact as the broadband damping. Lift clears the
            // spectral loss without having to restart the filter history.
            let contact = shaped_felt.then(|| self.damper_felt.contact(self.dg));
            let mut rub = F4::zero();
            let one = F4::splat(1.0);
            let mut b = [F4::zero(); NS];
            for s in 0..NS {
                let ls = self.loss_g[s] * self.decay * x[s] + self.loss_p[s] * self.loss_s[s];
                self.loss_s[s] = ls;
                let eta = self.eta[s];
                // First-order conversion from delay reduction to all-pass
                // coefficient: d(eta)/d(-delay) = (1 + eta)^2 / 2.
                let one_plus_eta = F4::splat(1.0) + eta;
                let tuned = eta + self.tension * one_plus_eta * one_plus_eta * F4::splat(0.5);
                let y = tuned * ls + self.frac_s[s];
                self.frac_s[s] = ls - tuned * y;
                let low = &mut self.damper_low[s];
                *low += (y - *low) * self.damper_low_coefficient;
                let gain = match contact {
                    Some(contact) => {
                        let loss = self.damper_felt.loss(s, y, contact);
                        if closing_felt {
                            rub += loss * y.max(-y);
                        }
                        one - loss
                    }
                    None => self.dg,
                };
                let felt_mix = (one - gain) * F4::splat(0.8);
                b[s] = -((y + felt_mix * (*low - y)) * gain);
            }
            if let Some(contact) = contact.filter(|_| closing_felt) {
                let speed = self.damper_felt.closing_speed(-lift_step, (1.0 / self.dt) as f32);
                // Unplayed dampers are covered by the common rail sound.
                acc.damper_landing[t] += self.released * contact.landing(speed);
                let friction = rub * speed;
                for (drive, pan) in acc.damper_rub[t].iter_mut().zip(self.damper_pan) {
                    *drive += friction * pan;
                }
            }
            // hammers
            let mut f = [F4::zero(); NS];
            if hammers {
                let (mut aa, mut ba, mut fa) = ([0.0f32; L], [0.0f32; L], [0.0f32; L]);
                for s in 0..NS {
                    aa[s * KPB..s * KPB + KPB].copy_from_slice(&a[s].to_array());
                    ba[s * KPB..s * KPB + KPB].copy_from_slice(&b[s].to_array());
                }
                hammers = false;
                for (k, v) in voices.iter_mut().enumerate() {
                    if v.hammer_moving() {
                        let (felt, stops) = v.hammer_step(k, &aa, &ba, &mut fa);
                        acc.felt[t] += felt;
                        acc.stops[t] += stops;
                        hammers |= v.hammer_moving();
                    }
                }
                for s in 0..NS {
                    f[s] = F4::from_slice(&fa[s * KPB..]);
                }
            }
            let (mut xk, mut en, mut front) = (F4::zero(), F4::zero(), F4::zero());
            for s in 0..NS {
                let tb = a[s] + f[s];
                // SAFETY: as above
                unsafe {
                    (b[s] + f[s]).write_ptr(buf.add(rows[2 * s] + KPB * i));
                    // (the bridge motion is added by `fixup`)
                    tb.write_ptr(buf.add(rows[2 * s + 1] + KPB * i));
                }
                // per key: bridge wave, energy
                xk += self.w[s] * tb;
                front -= self.w[s] * a[s];
                en += tb * tb;
            }
            let xk = xk * self.z;
            self.e_acc += en;
            // direct radiation
            self.hp_s += self.hp_c * (xk - self.hp_s);
            self.lp_s += self.lp_c * (xk - self.hp_s - self.lp_s);
            let out = &mut acc.out[t];
            self.tail_pickup += self.tail_slew * (self.tail_target - self.tail_pickup);
            let pickup = self.lp_s * (one + self.tail_pickup) * self.passive_gain;
            self.attack_pickup += self.attack_slew * (self.attack_target - self.attack_pickup);
            let onset = self.lp_s * self.attack_pickup;
            out[0] += self.gl * pickup + self.string_pan[0] * onset;
            out[1] += self.gr * pickup + self.string_pan[1] * onset;
            out[2] += self.lp_s * self.passive_gain;
            if let Some(contact) = contact.filter(|_| release) {
                // The live bridge wave carries strike strength, beating and
                // decay. No extra impulse on a silent key or an open damper.
                let drive = xk * contact.pressure * self.release_gain;
                let [fundamental, octave, sixth] = &mut self.release_modes;
                let tail = fundamental.step(drive) + octave.step(drive) + sixth.step(drive);
                out[0] += self.damper_pan[0] * tail;
                out[1] += self.damper_pan[1] * tail;
            }
            // Use the last real string in each lane even when a bank spans
            // the bichord/trichord break. Singles have zero rocking pickup.
            let second = a[1] + f[1];
            let outer = if NS == 3 { second + third_string * ((a[2] + f[2]) - second) } else { second };
            let difference = (a[0] + f[0]) - outer;
            self.rocking_state += self.lp_c * (self.rocking_gain * difference - self.rocking_state);
            let lagged = self.rocking_state * self.rocking_pole + self.rocking_delay;
            self.rocking_delay = self.rocking_state - self.rocking_pole * lagged;
            let common = lagged * self.rocking_body;
            out[0] += (common + self.rocking_state) * self.passive_gain;
            out[1] += (common - self.rocking_state * F4::splat(0.65)) * self.passive_gain;
            let front = self.duplex[0].step(front * self.z);
            let rear = self.duplex[1].step(xk);
            // Convert the normalized segment velocity to the same pickup
            // scale as the bright part of the bridge radiation. Keep the
            // force fed back to the bridge separately bounded.
            let ring = F4::splat(duplex_gain) * (F4::splat(3.4) * front + F4::splat(2.7) * rear);
            for (output, pan) in acc.duplex[t].iter_mut().zip(self.string_pan) {
                *output += pan * ring * self.passive_gain;
            }
            // A small fraction of the rear afterlength acts back through
            // the bridge. The front segment is picked up on the capo side.
            let bridge_wave = xk + F4::splat(0.019 * duplex_gain) * rear;
            // (keys at rest send nothing: their waves are zero)
            let sz = &mut acc.s[t][self.zb..self.zb + ZSPAN];
            for j in 0..ZSPAN {
                sz[j] += self.wz[j] * bridge_wave;
            }
            self.xk[t] = xk.to_array();
            if longs {
                for (k, v) in voices.iter_mut().enumerate() {
                    if self.long_on[k] {
                        // (string 0 of the key, after this sample was written)
                        let line = |g: usize| {
                            let len = self.lines[g].del[k] as usize;
                            Line { buf: &self.buf, first: rows[g] + KPB * (i + 1) - KPB * len + k, len }
                        };
                        let fl = long_gain * v.step_longitudinal(&line(0), &line(1));
                        acc.fl[t][v.zone] += v.sc[0] * fl;
                        acc.fl[t][v.zone + 1] += v.sc[1] * fl;
                    }
                }
            }
        }
    }

    /// Add the motion of the bridge (`vz[zone][t]`, [m/s]) to the waves that
    /// `phase_a` reflected there in samples `b_done .. a_done`.
    pub fn fixup(&mut self, voices: &[Voice], vz: &[[f32; CHUNK]; NZONES]) {
        let (t0, n) = (self.b_done, self.a_done - self.b_done);
        self.b_done = self.a_done;
        if n == 0 {
            return;
        }
        // bridge velocity at each key (those at rest: whatever, times zero)
        for (k, v) in voices.iter().enumerate() {
            if self.active[k] {
                let (c0, c1) = (v.sc[0] as f32, v.sc[1] as f32);
                let (v0, v1) = (&vz[v.zone][t0..t0 + n], &vz[v.zone + 1][t0..t0 + n]);
                for (y, (&a, &b)) in self.vb[k][..n].iter_mut().zip(v0.iter().zip(v1)) {
                    *y = c0 * a + c1 * b;
                }
            }
        }
        let on = F4::from_array(std::array::from_fn(|k| if self.active[k] { 1.0 } else { 0.0 }));
        let bias = F4::splat(BIAS) * on;
        let wn: [F4; MAX_STRINGS] = std::array::from_fn(|s| F4::from_slice(&self.wn[s * KPB..]) * on);
        // the rows written in these `n` samples, per string vector
        let ends: [usize; MAX_STRINGS] = std::array::from_fn(|s| self.lines[2 * s + 1].row(self.pos) - KPB * n);
        for i in 0..n {
            let u = F4::new(self.vb[0][i], self.vb[1][i], self.vb[2][i], self.vb[3][i]);
            for s in 0..self.ns {
                let row = &mut self.buf[ends[s] + KPB * i..];
                (F4::from_slice(row) + (bias + wn[s] * u)).write_to(row);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shifting_the_strike_preserves_the_tuned_round_trip() {
        for fs in [44_100.0, 48_000.0, 96_000.0] {
            for note in [21, 60, 84, 108] {
                let voice = Voice::new(fs, Unison::Acoustic.key_params(note), MAX_AP, MAX_BQ, 0.0);
                for string in &voice.strings {
                    for (pitch, trim) in [(1.0, 0.0), (1.0, 0.8), (415.0 / 440.0, 1.0), (465.0 / 440.0, 1.0)] {
                        let [base, detuned] = string.trim_omega;
                        let omega = if pitch == 1.0 {
                            base + (detuned - base) * trim
                        } else {
                            base * pitch * (detuned / base).powf(trim)
                        };
                        let delay = |design: &LoopDesign, front: f64| {
                            (design.nl + design.nr) as f64
                                + (ap_phase(front, omega) + ap_phase(design.eta, omega)) / omega
                        };
                        let (original, bypass) = string.tuned_loop(pitch, trim, voice.front_reflection, 0.0);
                        assert_eq!(bypass, 1.0);
                        for shift in [-0.04, 0.04] {
                            let (shifted, front) = string.tuned_loop(pitch, trim, voice.front_reflection, shift);
                            assert!(shifted.nl >= 1 && shifted.nr >= 1);
                            assert!(front.abs() <= 1.0 && shifted.eta.abs() < 1.0);
                            assert!((delay(&shifted, front) - delay(&original, bypass)).abs() < 1e-9);
                            let moved = shifted.nl as f64 + ap_phase(front, omega) / omega - original.nl as f64;
                            if shift > 0.0 || original.nl > 1 {
                                assert!(moved * shift > 0.0, "note {note} at {fs} Hz");
                            }
                        }
                    }
                }
            }
        }
    }
}
