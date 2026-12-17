//! One piano key: hammer + 2..3 coupled digital waveguide strings.
//!
//! This module designs the strings of a key and holds what is computed per
//! key in double precision (hammer contact, longitudinal force, the lever
//! on the bridge). The string loops themselves run in `bank.rs`, four keys
//! at a time.
//!
//! Each string is a pair of delay lines meeting at the striking point
//! (velocity waves):
//!
//! ```text
//!   agraffe  <--- line L (round trip, x -1) ---  [hammer]  --- line R (round trip) ---> bridge
//!                                                              dispersion allpasses
//!                                                              loss filter, tuning allpass
//! ```
//!
//! The strings of a key share a resistive bridge (Weinreich coupling), which
//! produces the double decay and beating of real unisons.

use crate::action::{Action, StopPulse};
use crate::concert::{ConcertGrand, StrikeVoicing};
use crate::bank::{Line, StringDesign, KPB, L};
use crate::design::*;
use crate::morph::MorphBank;
use crate::simd::F4;
use std::f64::consts::PI;
use std::sync::Arc;

pub struct Hammer {
    action: Action,
    keybed: StopPulse,
    keybed_body: StopPulse,
    key_return: StopPulse,
    backcheck: StopPulse,
    keybed_level: f64,
    key_speed: f64,
    mass: f64,
    k: f64,
    p: f64,
    /// diagnostics
    pub contact_samples: u32,
    pub peak_force: f64,
    /// u^(p-1) lookup table.
    pow_tab: Arc<[f64]>,
}

/// Local hammer surface under a string at the start of a stroke.
#[derive(Clone, Copy)]
struct FeltContact {
    stiffness: f64,
    clearance: f64,
    core_depth: f64,
}

impl FeltContact {
    fn unshifted(key: &KeyParams, string: usize) -> Self {
        Self {
            stiffness: key.strike[string],
            clearance: key.contact_gaps[string],
            core_depth: 0.00065 - 0.00040 * key.bridge_pos,
        }
    }

    fn shifted(key: &KeyParams, string: usize, travel: f64, voicing: f64) -> Self {
        let mut felt = Self::unshifted(key, string);
        felt.stiffness *= voicing;
        if travel <= 0.0 || string >= key.n_struck {
            return felt;
        }

        // The neighbouring felt is less compacted than the original
        // string grooves. Groove width and indentation vary across the head.
        let groove = hash01(key.midi as u32 * 32 + 11 + string as u32);
        let fresh = smooth_contact(travel / (0.70 + 0.20 * groove));
        let treble = ((key.midi as f64 - 84.0) / 24.0).clamp(0.0, 1.0);
        felt.stiffness *= 1.0 - fresh * (0.30 - 0.20 * treble);
        felt.core_depth *= 1.0 + fresh * (0.25 - 0.10 * treble);
        felt.clearance -= fresh * (10e-6 + groove * 12e-6);

        // On a trichord only the outer string crosses the bevel and then
        // clears the hammer. Wound single strings and bichords stay on it.
        if key.n_struck == 3 && string == 2 {
            let edge = 0.25 + 0.12 * key.bridge_pos + 0.06 * groove;
            let clear = 0.88 + 0.08 * groove;
            let bevel = smooth_contact((travel - edge) / (clear - edge));
            felt.stiffness *= 1.0 - bevel;
            felt.clearance += bevel * (0.00013 - 0.000055 * key.bridge_pos);
        }
        felt
    }
}

fn smooth_contact(fraction: f64) -> f64 {
    let x = fraction.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

// Ease into the full treble pickup around Bb5–C6. Taper the voicing on
// either side so a chromatic run has no hard change of register.
fn treble_transition(key: &KeyParams) -> f64 {
    if key.front_support != FrontSupport::Capo {
        return 0.0;
    }
    interp(key.midi as f64, &[(79.0, 0.0), (82.0, 1.0), (84.0, 1.0), (87.0, 0.0)], false)
}

/// Changes to radiation and string loss from first contact to aftersound.
/// The waveguides, including their previous motion, remain the sound source.
#[derive(Default)]
struct StrikeEnvelope {
    age: f64,
    attack_rate: f64,
    attack_level: f64,
    shading: f64,
    loss_rate: f64,
    loss_per_trip: f64,
}

impl StrikeEnvelope {
    fn contact(key: &KeyParams, hammer: &Hammer, speed: f64, residual: f64) -> Self {
        if key.front_support == FrontSupport::Rigid {
            return Self::default();
        }
        let note = key.midi as f64;
        let touch = hammer.key_speed;
        // Compare the impact energy with the returning travelling waves.
        // A light replay over a ringing unison should not re-accent the old tone.
        let blow = 0.5 * hammer.mass * speed.powi(2);
        let ringing = key.z * residual / key.f1;
        let fresh = blow / (blow + ringing + 1e-15);
        let middle = key.middle_weight;
        let attack = interp(note, &[(41.0, 0.079), (55.0, 0.148), (67.0, 0.156),
            (72.0, 0.106), (79.0, 0.141), (91.0, 0.084),
            (108.0, 0.052)], false) * (1.15 - 0.35 * touch);

        // A finite extra loss during the transition to the slow modes.
        // Bass and middle strings settle later. Around G5–C6 the first unison beat
        // already takes much of the energy out of the common bridge motion.
        let seconds = interp(note, &[(21.0, 1.85), (43.0, 1.5), (60.0, 1.78),
            (67.0, 1.74), (72.0, 1.22), (79.0, 0.24), (91.0, 0.18)], false)
            * (1.12 - 0.26 * touch);
        let loss_db = interp(note, &[(21.0, 0.6), (43.0, 1.7), (60.0, 4.2),
            (68.0, 4.1), (74.0, 2.1), (79.0, 1.6), (84.0, 1.1), (91.0, 0.0)], false);
        Self {
            age: 0.0,
            attack_rate: attack.recip(),
            // Close pickup of a light middle-register stroke favours the
            // fundamental. Progressively expose the overtones with pressure.
            attack_level: fresh * (0.89 + 0.26 * touch + 0.65 * middle * (1.0 - touch)),
            shading: fresh * (key.treble_weight * (0.46 - 0.28 * touch)
                + middle * (0.60 - 0.40 * touch)),
            loss_rate: seconds.recip(),
            loss_per_trip: fresh * loss_db * (0.80 + 0.46 * touch) / (8.686 * seconds * key.f1),
        }
    }

    fn attack(&self) -> f64 {
        smooth_contact(1.0 - self.age * self.attack_rate)
    }

    fn loop_gain(&self) -> f64 {
        // 6x(1-x) has unit area. Integrate the requested dB loss over
        // string round trips, then leave the calibrated late decay alone.
        let x = self.age * self.loss_rate;
        if x >= 1.0 || self.loss_per_trip == 0.0 {
            return 1.0;
        }
        let loss = self.loss_per_trip * 6.0 * x * (1.0 - x);
        (2.0 - loss) / (2.0 + loss)
    }
}

/// Longitudinal string motion driven by the transverse vibration
/// (tension modulation): the source of the "phantom" partials at sums of
/// transverse partial frequencies and of the longitudinal mode ring.
struct Longitudinal {
    on: bool,
    stride: usize,
    /// (E A / 2 L) * (dx / c^2) per squared wave sum.
    coef: f64,
    /// cos(pi x / L) at the quadrature points (left / right of the hammer).
    cl: Vec<f32>,
    cr: Vec<f32>,
    /// Radiated share of the first longitudinal mode (complex one-pole).
    mode_share: f64,
    pr: f64,
    pi: f64,
    sr: f64,
    si: f64,
    mode_gain: f64,
    hp_c: f64,
    hp_s: f64,
    /// Peak of the force over the current observation window.
    peak: f64,
    count: u32,
    /// The force is evaluated every `every` samples.
    every: u32,
    phase: u32,
    held: f64,
}

pub struct Voice {
    pub key: KeyParams,
    pub(crate) front_reflection: EndReflection,
    pub(crate) duplex: [crate::resonators::Mode; 2],
    voicing: StrikeVoicing,
    /// The strings as designed (they run in the key's `Bank`): for the key
    /// when it is struck, and with the cheaper dispersion filter for when
    /// its strings only ring along (see `LIGHT_BQ`).
    pub strings: Vec<StringDesign>,
    pub light: Vec<StringDesign>,
    /// Which of the two the bank holds at the moment.
    pub is_light: bool,
    pub(crate) has_light_design: bool,
    hammer_strings: usize,
    pub(crate) excitation_gain: f64,
    pol_leak: f64,
    pub z: f64,
    inv2z: f64,
    /// Z * sum(w_i^2): what the strings add to the bridge impedance.
    pub k_bridge: f64,
    /// Coupling of this key to the bridge zones (lever ratio x interpolation).
    pub zone: usize,
    pub sc: [f64; 2],
    /// Left / right gains of the direct radiation (bass slightly left).
    pub pan: [f64; 2],
    /// Coupling of the struck key; `sc` is `symp_lever` times this until the
    /// key is struck (see `SYMPATHETIC_LEVER`).
    sc_full: [f64; 2],
    symp_lever: f64,
    /// Current lever relative to `sc_full` (1 = struck key).
    lever: f64,
    lever_coef: f64,
    struck: bool,
    /// String energy (mean of the squared bridge waves over the last 64 or
    /// more samples): the latest value and the largest since the last strike.
    e_last: f64,
    e_peak: f64,
    pitch_drive: f64,
    pitch_remaining: usize,
    wave_energy: f64,
    pitch_peak: f64,
    energy_smoothing_samples: f64,
    time_since_strike: f64,
    /// Fade only never-struck strings if the file player runs low on audio.
    pub(crate) passive_gain: f32,
    contact_texture: f64,
    texture_state: [f64; 2],
    texture_coefficients: [f64; 2],
    texture_seed: u32,
    attack_grain: f64,
    strike_grain: f64,
    grain_tail: f64,
    grain_decay: f64,
    pub hammer: Hammer,
    felt: [FeltContact; MAX_STRINGS],
    /// Hammer contact state per string.
    ys: [f64; MAX_STRINGS],
    xi_prev: [f64; MAX_STRINGS],
    f_prev: [f64; MAX_STRINGS],
    long: Longitudinal,
    /// Damper lift for a shaped felt, round-trip gain for the reference
    /// damper. Both reach 1 for an open string.
    pub damp_target: f64,
    pub(crate) damper_seated_loss: f32,
    pub(crate) damper_low_coefficient: f32,
    pub(crate) damper_close_coefficient: f32,
    pub decay_gain: f64,
    damp_on: f64,
    pub held: bool,
    pub active: bool,
    pub keep_alive: bool,
    dt: f64,
    hyst: f64,
    e_sum: f64,
    e_cnt: usize,
    /// Consecutive samples below the silence threshold.
    quiet: usize,
    quiet_limit: usize,
    /// Direct radiation of the strings' tone (see `voicing.rs`): gain and
    /// the coefficients of its band-pass (below half the fundamental the
    /// bridge wave holds the thump of the blow, far above it the string
    /// is brighter than what the soundboard radiates).
    pub direct_g: f64,
    pub direct_hp_c: f64,
    direct_lp_c: f64,
    envelope: StrikeEnvelope,
    /// The key's bridge wave `Z sum(w_i a_i)` of the latest sample.
    pub bridge: f64,
    /// Timbre correction of the key (see `morph.rs`): one resonator per
    /// partial. Runs while the key sounds its own note (`morph_fade` > 0).
    morph: MorphBank,
    pub morph_fade: f64,
}

/// `Voice::update_lever` is called once per this many samples.
pub const LEVER_STEP: usize = 32;
/// A struck key counts as sounding its own note until its string energy has
/// fallen to this fraction of the largest value since the strike (-40 dB).
const STRUCK_RANGE: f64 = 1.0e-4;

/// Longitudinal force [N] below which the longitudinal model is switched off.
const LONG_FLOOR: f64 = 2.0e-3;
/// Strings with at least this many quadrature points evaluate the force
/// every other time (see `Voice::new`).
const LONG_SLOW_POINTS: usize = 40;

/// Felt compression table: POW_N steps up to POW_MAX metres.
const POW_N: usize = 4096;
const POW_MAX: f64 = 0.004;
const POW_SCALE: f64 = POW_N as f64 / POW_MAX;

/// Implicit contact with a compliant felt surface over a denser core.
/// The Newton derivative includes the change of stiffness with compression.
#[inline]
fn solve_force(k: f64, p: f64, core_depth: f64, xi0: f64, c: f64, f_init: f64, tab: &[f64]) -> f64 {
    if xi0 <= 0.0 {
        return 0.0;
    }
    let f_max = xi0 / c;
    let mut f = if f_init > 0.0 && f_init < 0.999 * f_max { f_init } else { 0.0 };
    for _ in 0..12 {
        let u = xi0 - c * f;
        // u^(p-1) from the table (linear interpolation); powf is the
        // dominant cost of a chord onset otherwise.
        let x = u * POW_SCALE;
        let up = if x >= 0.0 && x < POW_N as f64 {
            let i = x as usize;
            tab[i] + (x - i as f64) * (tab[i + 1] - tab[i])
        } else {
            u.powf(p - 1.0)
        };
        let core = u / (core_depth + u);
        let stiffness = 0.56 + 0.85 * core;
        let g = f - k * up * u * stiffness;
        let dg = 1.0 + k * c * up * (p * stiffness + 0.85 * core * (1.0 - core));
        let nf = (f - g / dg).max(0.0);
        if (nf - f).abs() <= 1e-6 * (1e-3 + nf) {
            return nf;
        }
        f = nf;
    }
    f
}

impl Voice {
    /// `tune_cents`: correction of the string tuning that compensates the
    /// pitch shift caused by the reactive part of the bridge admittance.
    pub fn new(fs: f64, key: KeyParams, max_ap: usize, max_bq: usize, tune_cents: f64) -> Voice {
        Self::with_hammer_table(fs, key, max_ap, max_bq, tune_cents, None)
    }

    pub(crate) fn hammer_table(&self) -> Arc<[f64]> {
        Arc::clone(&self.hammer.pow_tab)
    }

    pub(crate) fn with_hammer_table(fs: f64, key: KeyParams, max_ap: usize, max_bq: usize,
        tune_cents: f64, hammer_table: Option<Arc<[f64]>>) -> Voice {
        let b1 = key.rate_after / 8.686;
        // Redistribute part of the broadband loss into flexural loss. At f1
        // the two changes cancel to first order, while partial n loses an
        // extra (n² - 1) times the transfer. Leave headroom for long decay
        // settings and keep the original rate for the player's Decay knob.
        let transfer = treble_transition(&key) * (0.40 * b1).min(3.0 / 8.686);
        let b3 = key.b3 + transfer / (2.0 * PI * key.f1).powi(2);
        let losses = std::array::from_fn::<_, MAX_STRINGS, _>(|i| {
            // Small differences in wire and terminations give the three treble
            // strings different aftersounds even when their pitches lock.
            let loss = 1.0 + 3.0 * key.treble_weight * key.b_var[i];
            design_loss(fs, key.f1, (b1 - transfer) * loss, b3 * loss)
        });
        let front_reflection = key.front_support.reflection(fs, key.f1);
        let budgets = [(max_ap, max_bq), (max_ap.min(LIGHT_AP), max_bq.min(LIGHT_BQ))];
        let (designs, _) = design_supported_dispersions(fs, key.f1, key.b_inh, losses[0].1, front_reflection, &budgets);
        let sum_w2: f64 = key.coupling[..key.n_wg].iter().map(|c| c * c).sum();
        let design = |disp: &Dispersion| -> Vec<StringDesign> {
            (0..key.n_wg)
                .map(|i| {
                    let (loss_g, loss_p) = losses[i];
                    let f = key.f1 * 2f64.powf((key.detune[i] + tune_cents) / 1200.0);
                    let di = vary_dispersion(fs, f, key.b_inh, disp, key.b_var[i]);
                    let (des, disp) = match tune_supported_loop(fs, f, loss_p, &di, key.strike_ratio, front_reflection).or_else(|| tune_supported_loop(fs, f, loss_p, disp, key.strike_ratio, front_reflection)) {
                        Some(d) => (d, if tune_supported_loop(fs, f, loss_p, &di, key.strike_ratio, front_reflection).is_some() { di } else { disp.clone() }),
                        None => (tune_supported_loop(fs, f, loss_p, &Dispersion::none(), key.strike_ratio, front_reflection).expect("string loop too short"), Dispersion::none()),
                    };
                    // Add up to ten cents between the outer strings, symmetrically
                    // about the coarse unison. Single strings retain both polarizations.
                    let cents = if key.n_struck == 1 { 0.0 } else {
                        10.0 * (i as f64 / (key.n_struck - 1) as f64 - 0.5)
                    };
                    let w = 2.0 * PI * f / fs;
                    let trim_omega = [w, w * 2f64.powf(cents / 1200.0)];
                    let trim_delay = trim_omega.map(|omega|
                        (2.0 * PI - disp.phase(omega) - loss_phase(loss_p, omega) - front_reflection.phase(omega)) / omega - des.nl as f64);
                    StringDesign {
                        nl: des.nl,
                        nr: des.nr,
                        m_ap: disp.m_ap,
                        a_ap: disp.a_ap,
                        bq: disp.poles.iter().map(|&(rho, th)| [rho * rho, -2.0 * rho * th.cos()]).collect(),
                        loss_g: loss_g * (1.0 - loss_p),
                        loss_p,
                        eta: des.eta,
                        trim_delay,
                        trim_omega,
                        w: key.coupling[i],
                    }
                })
                .collect()
        };
        let strings = design(&designs[0].0);
        // (the same filter, if the key's full design is within the budget)
        let has_light_design = designs[1].0.cost() < designs[0].0.cost();
        let light = if has_light_design { design(&designs[1].0) } else { strings.clone() };
        let damp_on = if key.damper_t60 > 0.0 { 10f64.powf(-3.0 / (key.damper_t60 * key.f1)) } else { 1.0 };
        let (zone, zf) = bridge_zone(key.midi);
        let quiet_limit = 2 * strings.iter().chain(&light).map(|w| w.nl + w.nr).max().unwrap() + 256;

        // Longitudinal model on the first string (the strings of a unison
        // move alike while the tension modulation is significant).
        let (hl, hr) = (strings[0].nl / 2, strings[0].nr / 2);
        // ~4 samples at 48 kHz between quadrature points, at most ~128 points
        let stride = ((4.0 * fs / 48000.0).round() as usize).max((hl + hr) / 128).max(1);
        let pts = |h: usize| if h > stride { (h - stride / 2).div_ceil(stride) } else { 0 };
        // The force is evaluated at 48 kHz, and at half of that on the long
        // strings (keys up to about D3), where it costs the most: their
        // partials end well below 6 kHz, so the force (whose components lie
        // at sums of two partial frequencies) is carried by 24 kHz, and the
        // soundboard, whose modes end at 10 kHz, does not pass on what
        // holding the value for two samples adds above 14 kHz.
        let slow = if pts(hl) + pts(hr) >= LONG_SLOW_POINTS { 2 } else { 1 };
        let every = slow * ((fs / 48000.0).round() as u32).max(1);
        let half = (hl + hr) as f64;
        let cl: Vec<f32> = (0..pts(hl)).map(|j| (PI * (hl as f64 - (stride / 2 + j * stride) as f64) / half).cos() as f32).collect();
        let cr: Vec<f32> = (0..pts(hr)).map(|j| (PI * (hl as f64 + (stride / 2 + j * stride) as f64) / half).cos() as f32).collect();
        let th = 2.0 * PI * key.f_long / fs;
        let fs_l = fs / every as f64;
        let th = th * fs / fs_l;
        // longitudinal modes are short lived (T60 ~ 0.07 s)
        let rl = (-100.0 / fs_l).exp();
        let (lpr, lpi) = (rl * th.cos(), rl * th.sin());
        // The first axial mode can ring well above the note being played.
        // Roll off its bridge radiation before the upper limit of the
        // model, where the undamped peak sounds like a separate whistle.
        let mode_limit = (0.2 * fs_l).min(8_200.0);
        let mode_fade = 0.44 * mode_limit;
        let mode_share = smooth_contact((mode_limit - key.f_long) / mode_fade);
        // This reduced model drives one axial mode from the first string
        // and scales it up for the whole unison. On the short upper strings
        // that can produce a concentrated whistle at the axial frequency.
        // Fade the force transferred to the board before the C♯6 cutoff.
        let longitudinal_share = 1.0 - smooth_contact((key.midi as f64 - 77.0) / 8.0);
        let long = Longitudinal {
            on: false,
            stride,
            coef: key.ea * stride as f64 / (4.0 * key.length * key.length * key.f1 * fs)
                * key.n_struck as f64 * longitudinal_share,
            mode_share,
            mode_gain: ((1.0 - lpr).powi(2) + lpi * lpi) / lpi,
            cl,
            cr,
            pr: lpr,
            pi: lpi,
            sr: 0.0,
            si: 0.0,
            hp_c: (-2.0 * PI * 20.0 / fs_l).exp(),
            hp_s: 0.0,
            peak: 0.0,
            count: 0,
            every,
            phase: 0,
            held: 0.0,
        };
        Voice {
            front_reflection,
            duplex: crate::duplex::segments(&key, fs, 1.0),
            voicing: ConcertGrand::F1.strike(key.midi, 0.0),
            hammer_strings: key.n_struck,
            excitation_gain: 1.0,
            pol_leak: key.pol_leak,
            z: key.z,
            inv2z: 1.0 / (2.0 * key.z),
            k_bridge: key.z * sum_w2,
            zone,
            sc: [1.0 - zf, zf],
            pan: [(1.0 - 0.25 * (key.bridge_pos - 0.5)).sqrt(), (1.0 + 0.25 * (key.bridge_pos - 0.5)).sqrt()],
            sc_full: [1.0 - zf, zf],
            symp_lever: 1.0,
            lever: 1.0,
            lever_coef: 1.0 - (-(LEVER_STEP as f64) / (0.4 * fs)).exp(),
            struck: false,
            e_last: 0.0,
            e_peak: 0.0,
            pitch_drive: 0.0,
            pitch_remaining: 0,
            wave_energy: 0.0,
            pitch_peak: 0.0,
            energy_smoothing_samples: fs * (1.0 / key.f1).max(0.004),
            time_since_strike: f64::INFINITY,
            passive_gain: 1.0,
            contact_texture: 0.0,
            texture_state: [0.0; 2],
            // Felt and wound wire radiate a softer contact transient in the bass.
            texture_coefficients: [-(-2.0 * PI * (420.0 + 550.0 * key.bridge_pos) / fs).exp_m1(), 0.0],
            texture_seed: (key.midi as u32) * 17 + 1,
            attack_grain: 0.0,
            strike_grain: 0.0,
            grain_tail: 0.0,
            grain_decay: (-1.0 / (fs * (0.0024 - 0.0010 * key.bridge_pos))).exp(),
            hammer: Hammer {
                action: Action::new(key.bridge_pos),
                keybed: StopPulse::default(),
                keybed_body: StopPulse::default(),
                key_return: StopPulse::default(),
                backcheck: StopPulse::default(),
                keybed_level: 0.0,
                key_speed: 0.0,
                mass: key.hammer_mass,
                k: key.hammer_k,
                p: key.hammer_p,
                contact_samples: 0,
                peak_force: 0.0,
                pow_tab: hammer_table.unwrap_or_else(|| {
                    (0..=POW_N).map(|i| (i as f64 / POW_SCALE).powf(key.hammer_p - 1.0)).collect()
                }),
            },
            felt: std::array::from_fn(|i| FeltContact::unshifted(&key, i)),
            ys: [0.0; MAX_STRINGS],
            xi_prev: [0.0; MAX_STRINGS],
            f_prev: [0.0; MAX_STRINGS],
            long,
            damp_target: if key.damper_shape.is_some() { 0.0 } else { damp_on },
            damper_seated_loss: (1.0 - damp_on) as f32,
            damper_close_coefficient: (1.0 - (-1.0 / (0.004 * fs)).exp()) as f32,
            damper_low_coefficient: (1.0 - (-2.0 * PI * (2.6 * key.f1).clamp(950.0, 4_800.0)
                * key.damper_shape.map_or(1.0, crate::damper::Shape::cutoff_scale) / fs).exp()) as f32,
            decay_gain: 1.0,
            damp_on,
            held: false,
            active: false,
            keep_alive: false,
            dt: 1.0 / fs,
            hyst: 0.072 + 0.024 * key.bridge_pos,
            e_sum: 0.0,
            e_cnt: 0,
            quiet: 0,
            quiet_limit,
            direct_g: 0.0,
            direct_hp_c: 1.0 - (-2.0 * PI * 0.5 * key.f1 / fs).exp(),
            direct_lp_c: 1.0 - (-2.0 * PI * (2.5 * key.f1).clamp(400.0 + 540.0 * key.winding_mass_share, 6200.0)
                * (1.0 - 0.20 * key.treble_weight) / fs).exp(),
            envelope: StrikeEnvelope::default(),
            bridge: 0.0,
            morph: MorphBank::default(),
            morph_fade: 0.0,
            strings,
            light,
            is_light: false,
            has_light_design,
            key,
        }
    }

    /// Per-partial gains of the timbre correction (`morph.rs`); empty: none.
    pub fn set_morph(&mut self, fs: f64, gains: &[[f64; 4]]) {
        self.morph = MorphBank::new(&crate::morph::bank(fs, &self.key, gains));
    }

    /// Scale the coupling to the bridge by the lever ratio `c` (the bridge
    /// is stiffer than the bare board; see `Engine::new`).
    pub fn set_coupling(&mut self, c: f64) {
        let s = self.sc_full[0] + self.sc_full[1];
        self.sc_full = [c * self.sc_full[0] / s, c * self.sc_full[1] / s];
        self.apply_lever();
    }

    /// Lever of the strings while they only ring along (not struck, or struck
    /// so long ago that their own note has died away), relative to the
    /// struck key's.
    pub fn set_sympathetic_lever(&mut self, l: f64) {
        self.symp_lever = l;
        if !self.struck {
            self.lever = l;
        }
        self.apply_lever();
    }

    fn apply_lever(&mut self) {
        let lever = self.lever * self.voicing.bridge * f64::from(self.passive_gain);
        self.sc = [lever * self.sc_full[0], lever * self.sc_full[1]];
    }

    pub(crate) fn fade_passive(&mut self, samples: usize, conserve: bool) -> bool {
        let fade = conserve && !self.held && self.time_since_strike.is_infinite();
        let step = (samples as f64 * self.dt / 0.018) as f32;
        let old = self.passive_gain;
        self.passive_gain = if fade { (old - step).max(0.0) } else { (old + step).min(1.0) };
        if self.passive_gain != old {
            self.apply_lever();
            return true;
        }
        false
    }

    /// Call every `LEVER_STEP` samples. Once the key has been released and
    /// its own note has fallen `STRUCK_RANGE` below its level after the
    /// strike, the strings (kept open by the pedal) go back, gradually, to
    /// the lever of strings that only ring along. Returns true if the
    /// coupling to the bridge changed.
    pub fn update_lever(&mut self) -> bool {
        if self.struck && !self.held && !self.hammer_moving() && self.e_last < STRUCK_RANGE * self.e_peak {
            self.struck = false;
        }
        let target = if self.struck { 1.0 } else { self.symp_lever };
        if self.lever == target {
            return false;
        }
        self.lever += (target - self.lever) * self.lever_coef;
        if (self.lever - target).abs() < 1.0e-3 {
            self.lever = target;
        }
        // the correction of the key's own note leaves along with its lever
        self.morph_fade = if self.symp_lever < 1.0 { ((self.lever - self.symp_lever) / (1.0 - self.symp_lever)).clamp(0.0, 1.0) } else { 0.0 };
        if self.morph_fade == 0.0 {
            self.morph.clear();
        }
        self.apply_lever();
        true
    }

    pub(crate) fn set_decay(&mut self, factor: f64) {
        // Change the broadband string loss while retaining the designed
        // frequency-dependent losses and the separately modeled damper.
        let factor = factor * self.voicing.sustain;
        self.decay_gain = ((1.0 - 1.0 / factor) * self.key.rate_after / (8.686 * self.key.f1)).exp();
    }

    pub(crate) fn set_strike_voicing(&mut self, voicing: StrikeVoicing, decay: f64) {
        self.hammer.mass = self.key.hammer_mass * voicing.mass;
        self.voicing = voicing;
        self.set_decay(decay);
    }

    pub fn set_hardness(&mut self, h: f64) {
        self.hammer.k = self.key.hammer_k * h;
    }

    pub fn strike(&mut self, v0: f64) {
        self.strike_with_pedal(v0, v0, 0.0, 0.0);
    }

    pub(crate) fn can_strike(&self) -> bool {
        self.hammer.action.can_strike()
    }

    pub(crate) fn hammer_moving(&self) -> bool {
        let h = &self.hammer;
        h.action.moving() || h.keybed.active() || h.keybed_body.active()
            || h.key_return.active() || h.backcheck.active() || self.grain_tail > 0.0
    }

    pub(crate) fn strike_with_pedal(&mut self, v0: f64, v_key: f64, soft_depth: f64, action_gain: f64) {
        if !self.can_strike() {
            self.hold_key();
            return;
        }
        let force = (v_key / 5.6).clamp(0.0, 1.0);
        // A closely repeated stroke has less travel to build hammer speed.
        // Blend back to the full stroke as the gap opens. A gentle stroke
        // loses a larger fraction of its speed than a committed one.
        let short_gap = smooth_contact((0.155 - self.time_since_strike) / 0.080);
        let light_touch = 1.0 - smooth_contact((force - 0.20) / 0.50);
        let repeat_speed = 1.0 - short_gap * (0.035 + 0.19 * light_touch);
        self.time_since_strike = 0.0;
        let felt_bandwidth = (2700.0 + 3200.0 * self.key.bridge_pos)
            * (1.0 - 0.32 * self.key.winding_mass_share) * (0.45 + 0.65 * force.sqrt())
            * (1.0 - 0.28 * treble_transition(&self.key))
            * (1.0 - 0.25 * soft_depth);
        self.texture_coefficients[1] = -(-2.0 * PI * felt_bandwidth * self.dt).exp_m1();
        self.pitch_drive = ((force - 0.35) / 0.65).clamp(0.0, 1.0).powi(2);
        self.pitch_remaining = 0;
        self.texture_state = [0.0; 2];
        self.grain_tail = 0.0;
        self.strike_grain = self.attack_grain * smooth_contact((force - 0.12) / 0.68)
            * (1.0 - 0.55 * soft_depth);
        self.felt = std::array::from_fn(|i| FeltContact::shifted(&self.key, i, soft_depth, self.voicing.felt));
        if self.strike_grain > 0.0 {
            // The grooves at the face of one hammer carry slightly different
            // loads. Change the contact, leaving the string tuning intact.
            for (i, felt) in self.felt[..self.key.n_struck].iter_mut().enumerate() {
                let groove = 2.0 * hash01(self.key.midi as u32 * 32 + 22 + i as u32) - 1.0;
                felt.clearance += 55e-6 * self.strike_grain * groove;
                felt.stiffness *= 1.0 + 0.24 * self.strike_grain * groove;
            }
        }
        self.hammer_strings = self.felt[..self.key.n_struck]
            .iter()
            .take_while(|felt| felt.stiffness > 0.0)
            .count();
        self.hammer.action.strike(v0 * repeat_speed, 0.16 * action_gain);
        self.hammer.keybed_level = action_gain * v_key;
        self.hammer.key_speed = force;
        self.hammer.contact_samples = 0;
        self.hammer.peak_force = 0.0;
        self.ys = [0.0; MAX_STRINGS];
        self.xi_prev = [0.0; MAX_STRINGS];
        self.f_prev = [0.0; MAX_STRINGS];
        self.hold_key();
        self.struck = true;
        self.lever = 1.0;
        self.morph_fade = 1.0;
        self.e_peak = 0.0;
        self.apply_lever();
        self.active = true;
        self.quiet = 0;
        self.long.on = self.long.coef > 0.0 && !self.long.cr.is_empty();
        self.long.peak = 0.0;
        self.long.count = 0;
    }

    pub(crate) fn set_contact_texture(&mut self, level: f64, grain: f64, force: f64) {
        // At light loads the felt stays in contact for several cycles of
        // a short string. Reduce the contribution of fine surface variation
        // to both the contact force and the sound radiated by the felt.
        let short_string = smooth_contact((self.key.midi as f64 - 80.0) / 13.0);
        let light_load = 1.0 - smooth_contact(force / 0.44);
        self.contact_texture = level * (1.0 - 0.96 * short_string * light_load);
        self.attack_grain = grain;
    }

    pub(crate) fn string_motion(&self) -> f64 {
        self.e_last.sqrt()
    }

    pub(crate) fn resume_strings(&mut self, displacement: [f64; MAX_STRINGS]) {
        self.ys = displacement.map(|y| y / self.excitation_gain);
    }

    #[cfg(test)]
    pub(crate) fn contact_positions(&self) -> &[f64] {
        &self.ys[..self.hammer_strings]
    }

    pub(crate) fn tension_delay_reduction(&self) -> f32 {
        if self.pitch_remaining == 0 || self.pitch_drive <= 0.0 || self.pitch_peak <= 0.0 {
            return 0.0;
        }
        let age = (self.pitch_remaining as f64 * self.dt / 0.11).clamp(0.0, 1.0);
        let remaining_energy = self.wave_energy / self.pitch_peak;
        let cents = 8.5 * self.pitch_drive * age * age * remaining_energy;
        (cents * (std::f64::consts::LN_2 / 1200.0) / (self.dt * self.key.f1)).min(0.25) as f32
    }

    pub(crate) fn string_decay(&self) -> f32 {
        (self.decay_gain * self.envelope.loop_gain()) as f32
    }

    pub(crate) fn direct_low_pass(&self) -> f64 {
        self.direct_lp_c * (1.0 - self.envelope.shading * self.envelope.attack())
    }

    pub(crate) fn direct_attack_pickup(&self) -> f32 {
        (self.key.attack_pickup * self.envelope.attack_level * self.envelope.attack()) as f32
    }

    pub(crate) fn released_strike(&self) -> bool {
        self.struck && !self.held
    }

    pub(crate) fn release_key(&mut self, velocity: f64, stop_level: f64) {
        self.held = false;
        // A slowly returning key lets the felt settle onto the string over
        // a longer interval. Keep the eventual felt pressure pedal-driven.
        let seconds = 0.004 * 2.0_f64.powf(1.0 - 2.0 * velocity);
        self.damper_close_coefficient = (-(-self.dt / seconds).exp_m1()) as f32;
        let travel = self.hammer.action.release(velocity);
        // The key reaches its upper cushion while the action is still
        // returning. A slow return makes a broader, softer stop.
        self.hammer.key_return.start(-stop_level, 0.004 - 0.002 * velocity, 0.45 * travel);
    }

    pub(crate) fn hold_key(&mut self) {
        self.held = true;
        // A repeated keystroke can catch the key before its upper stop.
        self.hammer.key_return.cancel_pending();
        self.lift_damper();
    }

    pub fn lift_damper(&mut self) {
        self.damp_target = 1.0;
    }

    pub(crate) fn set_damper_pedal(&mut self, position: f64) {
        if self.held || position == 1.0 {
            self.lift_damper();
        } else if position == 0.0 {
            self.drop_damper();
        } else if self.key.damper_shape.is_some() {
            self.damp_target = position;
        } else {
            // Scale the loss in dB: contact pressure falls increasingly
            // gently toward full lift. Bank smooths the gain sample by sample.
            let contact = 1.0 - position;
            self.damp_target = self.damp_on.powf(contact * contact);
        }
    }

    pub(crate) fn set_damper_from_rail(&mut self, position: f64) {
        let previous = self.damp_target;
        self.set_damper_pedal(position);
        if self.damp_target < previous {
            if let Some(shape) = self.key.damper_shape {
                self.damper_close_coefficient = (-(-self.dt / shape.rail_settling_time()).exp_m1()) as f32;
            }
        }
    }

    pub fn drop_damper(&mut self) {
        self.damp_target = if self.key.damper_shape.is_some() { 0.0 } else { self.damp_on };
    }

    /// Back to rest (the strings themselves: `Bank::clear_key`).
    pub fn reset(&mut self) {
        self.envelope = StrikeEnvelope::default();
        self.wave_energy = 0.0;
        self.pitch_remaining = 0;
        self.time_since_strike = f64::INFINITY;
        self.passive_gain = 1.0;
        self.texture_state = [0.0; 2];
        self.grain_tail = 0.0;
        self.hammer.action.reset();
        self.hammer.keybed = StopPulse::default();
        self.hammer.keybed_body = StopPulse::default();
        self.hammer.key_return = StopPulse::default();
        self.hammer.backcheck = StopPulse::default();
        self.struck = false;
        self.lever = self.symp_lever;
        self.e_last = 0.0;
        self.e_peak = 0.0;
        self.apply_lever();
        self.long.on = false;
        self.long.sr = 0.0;
        self.long.si = 0.0;
        self.long.hp_s = 0.0;
        self.long.held = 0.0;
        self.active = false;
        self.quiet = 0;
        self.e_sum = 0.0;
        self.e_cnt = 0;
        self.bridge = 0.0;
        self.morph_fade = 0.0;
        self.morph.clear();
    }

    /// True once the strings have been silent for longer than two round trips.
    pub fn is_silent(&self) -> bool {
        !self.hammer_moving() && self.quiet > self.quiet_limit
    }

    pub fn n_strings(&self) -> usize {
        self.strings.len()
    }

    /// One sample of the hammer in slot `k` of its bank. `a`, `b`: the waves
    /// arriving at the striking point from the agraffe and from the bridge
    /// side; `f`: what the hammer adds to both [m/s], per lane. Returns the
    /// felt and mechanical-stop forces transmitted to the case [N].
    pub(crate) fn hammer_step(&mut self, k: usize, a: &[f32; L], b: &[f32; L], f: &mut [f32; L]) -> (f32, f32) {
        let dt = self.dt;
        let c_f = dt * self.inv2z;
        let h = &mut self.hammer;
        // During a repetition the jack still drives the hammer for several
        // milliseconds. Follow the strings even on the final drive sample.
        if h.action.at_let_off() {
            for i in 0..self.hammer_strings {
                h.action.limit_launch_height(self.ys[i] + self.felt[i].clearance);
            }
        } else if h.action.driving() {
            for i in 0..self.hammer_strings {
                let l = i * KPB + k;
                self.ys[i] += dt * (f64::from(a[l]) + f64::from(b[l])) / self.excitation_gain;
            }
        }
        let (height, check) = h.action.advance(dt, self.held);
        if check > 0.0 {
            h.backcheck.start(check, 0.0028, 0.0);
        }
        let action_sound = h.keybed.step(dt) + h.keybed_body.step(dt)
            + h.backcheck.step(dt) + h.key_return.step(dt);
        if height.is_none() && self.grain_tail == 0.0 {
            return (0.0, action_sound as f32);
        }
        self.texture_seed ^= self.texture_seed << 13;
        self.texture_seed ^= self.texture_seed >> 17;
        self.texture_seed ^= self.texture_seed << 5;
        let noise = f64::from(self.texture_seed) / f64::from(u32::MAX) * 2.0 - 1.0;
        for (state, coefficient) in self.texture_state.iter_mut().zip(self.texture_coefficients) {
            *state += coefficient * (noise - *state);
        }
        let texture = self.texture_state[1] - self.texture_state[0];
        let roughness = self.contact_texture * texture;
        let grain = self.strike_grain * texture;
        // The blow leaves a brief mechanical tail that can only decay
        // once the felt stops driving it.
        let residual = self.grain_tail * texture;
        self.grain_tail *= self.grain_decay;
        if self.grain_tail < 0.002 {
            self.grain_tail = 0.0;
        }
        let Some(height) = height else {
            return ((residual * self.excitation_gain) as f32, action_sound as f32);
        };
        let mut f_tot = 0.0;
        let mut felt_drive = 0.0;
        let mut f_first = 0.0;
        let mut still_touching = false;
        for i in 0..self.strings.len() {
            let l = i * KPB + k;
            let fi;
            if i < self.hammer_strings {
                // Solve contact in untrimmed units so regulating a key preserves its touch curve.
                let v_free = (a[l] as f64 + b[l] as f64) / self.excitation_gain;
                let contact = self.felt[i];
                let felt = height - contact.clearance;
                let xi0 = felt - (self.ys[i] + dt * v_free);
                let compression_speed = (xi0.max(0.0) - self.xi_prev[i]) / dt;
                // Loading the felt is stiffer than unloading it. A bounded
                // velocity term keeps the contact force nonnegative.
                let viscosity = if compression_speed >= 0.0 { self.hyst } else { self.hyst * 1.25 };
                let hf = (1.0 + viscosity * compression_speed).clamp(0.5, 1.5);
                let groove_response = [1.0, -0.65, 0.45][i];
                let stiffness = h.k * contact.stiffness * hf
                    * (1.0 + 0.07 * roughness + 0.42 * groove_response * grain);
                let force = solve_force(stiffness, h.p, contact.core_depth, xi0, c_f, self.f_prev[i], &h.pow_tab);
                self.f_prev[i] = force;
                fi = force * self.inv2z;
                self.ys[i] += dt * (v_free + fi);
                self.xi_prev[i] = (felt - self.ys[i]).max(0.0);
                f_tot += force;
                // Fibres rub most as they load; the unloading felt is quieter.
                let loading = compression_speed.max(0.0);
                felt_drive += force * (0.32 + 1.05 * loading / (0.6 + loading));
                if i == 0 {
                    f_first = fi;
                }
                if xi0 > -1.0e-4 {
                    still_touching = true;
                }
            } else if i >= self.key.n_struck {
                fi = self.pol_leak * f_first;
            } else {
                fi = 0.0;
            }
            f[l] = (fi * self.excitation_gain) as f32;
        }
        if let Some(speed) = h.action.react(dt, f_tot / h.mass, f_tot, still_touching) {
            self.envelope = StrikeEnvelope::contact(&self.key, h, speed,
                self.wave_energy / self.excitation_gain.powi(2));
            self.pitch_remaining = (0.11 / dt) as usize;
            self.wave_energy = 0.0;
            self.pitch_peak = 0.0;
            let delay = 0.0025 + 0.0065 * (1.0 - h.key_speed);
            h.keybed.start(0.84 * h.keybed_level, 0.0045 - 0.002 * h.key_speed, delay);
            let body_weight = ((self.key.midi as f64 - 68.0) / 40.0).clamp(0.0, 1.0);
            h.keybed_body.start(0.28 * h.keybed_level * body_weight, 0.008, delay);
        }
        if f_tot > 0.0 {
            h.contact_samples += 1;
            if f_tot > h.peak_force {
                h.peak_force = f_tot;
            }
        }
        self.grain_tail = self.grain_tail.max(0.075 * self.strike_grain * felt_drive);
        let radiated = (0.10 * roughness + 0.30 * grain) * felt_drive + residual;
        ((radiated * self.excitation_gain) as f32, action_sound as f32)
    }

    /// Book the string energy of the last `n` samples (sum of the squared
    /// bridge waves) and the latest bridge wave.
    pub fn account(&mut self, energy: f64, n: usize, bridge: f64) {
        self.bridge = bridge;
        self.time_since_strike += n as f64 * self.dt;
        self.envelope.age += n as f64 * self.dt;
        self.pitch_remaining = self.pitch_remaining.saturating_sub(n);
        // Average over at least one period, even after tension has relaxed:
        // a later hammer may meet these waves at any point in the cycle.
        let samples = n as f64;
        self.wave_energy += (energy - samples * self.wave_energy)
            / (self.energy_smoothing_samples + samples);
        if self.pitch_remaining > 0 && self.pitch_drive > 0.0 {
            self.pitch_peak = self.pitch_peak.max(self.wave_energy);
        }
        self.e_sum += energy;
        self.e_cnt += n;
        if self.e_cnt >= 64 {
            let mean = self.e_sum / self.e_cnt as f64;
            if mean < 1e-13 * self.strings.len() as f64 {
                self.quiet += self.e_cnt;
            } else {
                self.quiet = 0;
            }
            self.e_last = mean;
            if mean > self.e_peak {
                self.e_peak = mean;
            }
            self.e_sum = 0.0;
            self.e_cnt = 0;
        }
    }

    /// The timbre correction for the bridge waves `x` of a chunk: added to
    /// the two microphone signals.
    #[inline]
    pub fn run_morph(&mut self, x: &[f32], gain: f32, ml: &mut [f32], mr: &mut [f32]) {
        if self.morph_fade > 0.0 && !self.morph.is_empty() {
            self.morph.process(x, gain * self.morph_fade as f32, ml, mr);
        }
    }

    #[inline]
    pub fn longitudinal_on(&self) -> bool {
        self.long.on
    }

    /// Longitudinal force at the bridge end [N] (tension change) from the
    /// contents of the two delay lines of the first string.
    pub fn step_longitudinal(&mut self, left: &Line, right: &Line) -> f64 {
        let lg = &mut self.long;
        lg.phase += 1;
        if lg.phase < lg.every {
            return lg.held;
        }
        lg.phase = 0;
        let st = lg.stride;
        let (mut t0, mut t1) = (0.0f32, 0.0f32);
        for (line, cw) in [(left, &lg.cl), (right, &lg.cr)] {
            let n = line.len;
            // outgoing wave written d+1 samples ago, returning wave n-d samples ago
            let d0 = st / 2;
            assert!(cw.is_empty() || d0 + (cw.len() - 1) * st < n);
            let (mut q0, mut q1) = (F4::zero(), F4::zero());
            let mut j = 0;
            while j + 4 <= cw.len() {
                let (ia, ib) = (n - 1 - d0 - j * st, d0 + j * st);
                let v = F4::new(line.get(ia), line.get(ia - st), line.get(ia - 2 * st), line.get(ia - 3 * st))
                    + F4::new(line.get(ib), line.get(ib + st), line.get(ib + 2 * st), line.get(ib + 3 * st));
                let e = v * v;
                q0 += e;
                q1 += F4::from_slice(&cw[j..]) * e;
                j += 4;
            }
            t0 += q0.sum();
            t1 += q1.sum();
            while j < cw.len() {
                let v = line.get(n - 1 - d0 - j * st) + line.get(d0 + j * st);
                let e = v * v;
                t0 += e;
                t1 += cw[j] * e;
                j += 1;
            }
        }
        let t0 = t0 as f64 * lg.coef;
        let t1 = t1 as f64 * lg.coef;
        let mut f = t0;
        if lg.mode_share > 0.0 {
            let (sr, si) = (lg.pr * lg.sr - lg.pi * lg.si + t1, lg.pi * lg.sr + lg.pr * lg.si);
            lg.sr = sr;
            lg.si = si;
            f += 2.0 * lg.mode_share * (lg.mode_gain * si - t1);
        }
        // remove the slowly varying mean tension
        lg.hp_s = f + lg.hp_c * (lg.hp_s - f);
        let out = f - lg.hp_s;
        // The force falls with the square of the string amplitude: stop
        // computing it once it has become negligible.
        lg.peak = lg.peak.max(out.abs());
        lg.count += 1;
        if lg.count >= 4096 {
            if lg.peak < LONG_FLOOR && !self.hammer.action.moving() {
                lg.on = false;
            }
            lg.peak = 0.0;
            lg.count = 0;
        }
        lg.held = out;
        out
    }
}

#[cfg(test)]
mod concert_tests {
    use super::*;
    use crate::engine::Engine;

    #[test]
    fn transition_loss_is_finite_and_independent_of_render_rate() {
        for midi in [24, 36, 60, 72, 84, 96, 108] {
            let mut totals = Vec::new();
            for (fs, frames) in [(44_100.0, 17), (48_000.0, 32), (96_000.0, 11)] {
                let key = Unison::Acoustic.key_params(midi);
                let mut v = Voice::new(fs, key, MAX_AP, MAX_BQ, 0.0);
                v.strike(3.0);
                v.envelope = StrikeEnvelope::contact(&v.key, &v.hammer, 3.0, 0.0);
                let mut db = 0.0;
                while v.envelope.age < 2.2 {
                    let gain = v.envelope.loop_gain();
                    assert!(gain > 0.0 && gain <= 1.0);
                    db -= 20.0 * gain.log10() * v.key.f1 * frames as f64 / fs;
                    v.account(0.0, frames, 0.0);
                }
                assert_eq!(v.string_decay(), 1.0);
                assert_eq!(v.direct_attack_pickup(), 0.0);
                if midi == 60 { assert!((4.0..4.6).contains(&db)); }
                if midi >= 96 { assert_eq!(db, 0.0); }
                totals.push(db);
            }
            assert!(totals.iter().all(|db| (db - totals[0]).abs() < 0.001));
        }
    }

    #[test]
    fn contact_starts_the_envelope_and_a_soft_repeat_respects_the_ringing_strings() {
        let mut piano = Engine::with_unison(48_000.0, Unison::Acoustic);
        let note = 84;
        let i = note - MIDI_LO;
        let mut play = |ringing: bool, touch: f64| {
            piano.all_off();
            assert_eq!(piano.voices[i].wave_energy, 0.0);
            assert_eq!(piano.voices[i].direct_attack_pickup(), 0.0);
            if ringing {
                piano.set_pedal(true);
                piano.note_on(note, 0.9);
                for _ in 0..8 { piano.process(960); }
                piano.note_off(note);
                piano.process(480);
            }
            piano.note_on(note, touch);
            assert_eq!(piano.voices[i].direct_attack_pickup(), 0.0);
            for _ in 0..64 {
                piano.process(32);
                let v = &piano.voices[i];
                if v.hammer.contact_samples > 0 {
                    return (v.direct_attack_pickup(), v.envelope.attack_rate);
                }
                assert_eq!(v.direct_attack_pickup(), 0.0);
            }
            panic!("missing hammer contact");
        };
        let soft = play(false, 0.22);
        let strong = play(false, 0.9);
        let repeat = play(true, 0.22);
        assert!(strong.0 > soft.0 && strong.1 > soft.1);
        assert!(repeat.0 > 0.0 && repeat.0 < soft.0);
    }

    #[test]
    fn axial_force_tapers_before_the_upper_register_cutoff() {
        for fs in [44_100.0, 48_000.0, 96_000.0] {
            let mut previous = 1.0;
            for midi in [77, 82, 83, 84, 85] {
                let key = Unison::Acoustic.key_params(midi);
                let mut voice = Voice::new(fs, key, MAX_AP, MAX_BQ, 0.0);
                let key = &voice.key;
                let unscaled = key.ea * voice.long.stride as f64 * key.n_struck as f64
                    / (4.0 * key.length * key.length * key.f1 * fs);
                let share = voice.long.coef / unscaled;
                match midi {
                    77 => assert!((share - 1.0).abs() < 1e-12),
                    82..=84 => assert!(share > 0.0 && share < previous && share < 0.35),
                    _ => assert_eq!(share, 0.0),
                }
                previous = share;
                voice.strike(2.0);
                assert_eq!(voice.longitudinal_on(), midi <= 84);
            }
        }
    }

    #[test]
    fn high_axial_modes_radiate_less_even_on_lower_keys() {
        for fs in [44_100.0, 48_000.0, 96_000.0] {
            let share = |midi| {
                let key = Unison::Acoustic.key_params(midi);
                Voice::new(fs, key, MAX_AP, MAX_BQ, 0.0).long.mode_share
            };
            assert_eq!(share(60), 1.0);
            assert!(share(67) < 1.0 && share(67) > share(72));
            assert!(share(72) > 0.0 && share(72) < 0.06);
            assert_eq!(share(74), 0.0);
        }
    }

    fn string_loop_phase(voice: &Voice, string: &StringDesign, w: f64, nr: usize, eta: f64) -> f64 {
        let mut phase = w * (string.nl + nr) as f64 + ap_phase(eta, w)
            + loss_phase(string.loss_p, w) + voice.front_reflection.phase(w)
            + string.m_ap as f64 * ap_phase(string.a_ap, w);
        for &[a2, a1] in &string.bq {
            let re = 1.0 + a1 * w.cos() + a2 * (2.0 * w).cos();
            let im = -a1 * w.sin() - a2 * (2.0 * w).sin();
            phase += 2.0 * (w + im.atan2(re));
        }
        phase
    }

    #[test]
    fn fine_tuning_closes_the_string_loop_at_the_requested_pitch() {
        for fs in [44_100.0, 96_000.0] {
            for midi in [21, 33, 44, 45, 69, 82, 83, 84, 89, 108] {
                let voice = Voice::new(fs, Unison::Acoustic.key_params(midi), MAX_AP, MAX_BQ, 0.0);
                for string in voice.strings.iter().chain(&voice.light) {
                    for trim in [0.0, 0.01, 0.37, 0.99, 1.0] {
                        let (nr, eta) = string.bridge_tuning(trim);
                        if voice.key.n_struck == 1 {
                            assert_eq!((nr, eta), (string.nr, string.eta));
                        }
                        let [base, full] = string.trim_omega;
                        let w = base * (full / base).powf(trim);
                        let phase = string_loop_phase(&voice, string, w, nr, eta);
                        assert!(eta.abs() < 1.0 && nr >= 1);
                        assert!((phase / (2.0 * PI) - 1.0).abs() < 3e-6, "key {midi}, trim {trim}");
                    }
                }
            }
        }
    }

    #[test]
    fn low_partials_stretch_upward_as_string_stiffness_increases() {
        for fs in [44_100.0, 48_000.0, 96_000.0] {
            for (midi, partial) in [(36, 5), (60, 5), (96, 3)] {
                let mut previous = f64::INFINITY;
                for scale in [0.72, 1.0, 1.35] {
                    let mut key = Unison::Acoustic.key_params(midi);
                    key.b_inh *= scale;
                    let voice = Voice::new(fs, key, MAX_AP, MAX_BQ, 0.0);
                    let string = &voice.strings[0];
                    let omega = string.trim_omega[0];
                    let n = partial as f64;
                    let target = 2.0 * PI * n;
                    let phase = |w| string_loop_phase(&voice, string, w, string.nr, string.eta);
                    let harmonic = phase(n * omega);
                    assert!((phase(omega) - 2.0 * PI).abs() < 1e-8);
                    assert!(harmonic < target && harmonic < previous, "MIDI {midi}, scale {scale}, {fs} Hz");
                    let b = voice.key.b_inh;
                    let w = omega * n * ((1.0 + b * n * n) / (1.0 + b)).sqrt();
                    assert!(1731.234 * (phase(w) / target - 1.0).abs() < 1.6, "MIDI {midi}, scale {scale}, {fs} Hz");
                    previous = harmonic;
                }
            }
        }
    }

    #[test]
    fn string_loop_loss_increases_with_frequency_and_copper_winding() {
        for fs in [44_100.0, 48_000.0, 96_000.0] {
            for midi in [36, 60, 82, 83, 84, 96] {
                let key = Unison::Acoustic.key_params(midi);
                let voice = Voice::new(fs, key.clone(), MAX_AP, MAX_BQ, 0.0);
                let decay = |f: f64, g: f64, p: f64| {
                    let w = 2.0 * PI * f / fs;
                    -20.0 * key.f1 * (g / (1.0 + p * p - 2.0 * p * w.cos()).sqrt()).log10()
                };
                for s in voice.strings.iter().chain(&voice.light) {
                    let fundamental = decay(key.f1, s.loss_g, s.loss_p);
                    let intermediate = decay(1.5 * key.f1, s.loss_g, s.loss_p);
                    let upper = decay(3.0 * key.f1, s.loss_g, s.loss_p);
                    assert!(fundamental > 0.0 && intermediate > fundamental && upper > intermediate);
                }
                // Compare against the same wire without the winding or treble correction.
                let bare_b3 = key_params(midi).b3 * acoustic_flexural_loss(midi);
                let (g, p) = design_loss(fs, key.f1, key.rate_after / 8.686, bare_b3);
                let first = &voice.strings[0];
                let extra = |f| decay(f, first.loss_g, first.loss_p) - decay(f, g * (1.0 - p), p);
                if key.winding_mass_share > 0.0 {
                    assert!(extra(3_000.0) > 2.0 && extra(key.f1).abs() < 0.02);
                } else if (82..=84).contains(&midi) {
                    assert!(extra(key.f1).abs() < 0.05);
                    assert!(extra(2.0 * key.f1) > 4.0 && extra(3.0 * key.f1) > 10.0);
                } else {
                    assert!(extra(3_000.0).abs() < 1e-8);
                }
            }
        }
    }

    #[test]
    fn una_corda_gradually_reduces_the_outer_string_impulse() {
        for fs in [44_100.0, 96_000.0] {
            for midi in [28, 38, 64, 100] {
                let mut voice = Voice::new(fs, Unison::Acoustic.key_params(midi), MAX_AP, MAX_BQ, 0.0);
                for speed in [0.75, 3.7] {
                    let mut strike = |travel| {
                        voice.reset();
                        voice.held = false;
                        voice.strike_with_pedal(speed, speed, travel, 0.0);
                        let mut impulse = [0.0; MAX_STRINGS];
                        let mut outgoing = [0.0; L];
                        let still = [0.0; L];
                        for _ in 0..(0.012 * fs) as usize {
                            outgoing.fill(0.0);
                            voice.hammer_step(0, &still, &still, &mut outgoing);
                            for (i, total) in impulse.iter_mut().enumerate() {
                                *total += f64::from(outgoing[i * KPB]);
                            }
                        }
                        impulse
                    };
                    let open = strike(0.0);
                    let slight = strike(0.01);
                    let partial = strike(0.55);
                    let deep = strike(0.78);
                    let full = strike(1.0);
                    let ratio = |x: [f64; MAX_STRINGS]| x[2] / (x[0] + x[1]);
                    let count = voice.key.n_struck;
                    for i in 0..count.min(2) {
                        assert!(full[i] > 0.0);
                        assert!((slight[i] / open[i] - 1.0).abs() < 0.015);
                    }
                    if count == 3 {
                        assert!((ratio(slight) / ratio(open) - 1.0).abs() < 0.015);
                        assert!(ratio(partial) < ratio(open) && ratio(partial) > ratio(deep),
                                "MIDI {midi}, {speed} m/s at {fs} Hz");
                        assert!(deep[2] > 0.0 && full[2] == 0.0);
                    }
                    if count == 1 {
                        assert!(full[1] > 0.0, "the second polarization still receives force");
                    }
                }
            }
        }
    }

    #[test]
    fn large_bass_excursions_do_not_preload_the_felt_at_let_off() {
        let mut v = Voice::new(48_000.0, Unison::Acoustic.key_params(21), MAX_AP, MAX_BQ, 0.0);
        let still = [0.0; L];
        let mut wave = [0.0; L];
        v.strike(0.6);
        v.resume_strings([-0.004; MAX_STRINGS]);
        v.hammer_step(0, &still, &still, &mut wave);
        assert!(wave[0] > 0.0 && wave[0] < 0.6, "first outgoing wave {}", wave[0]);
    }

    #[test]
    fn tension_tracks_energy_loss_independently_of_key_gain() {
        let measure = |gain: f64, ring: bool| {
            let mut v = Voice::new(48_000.0, Unison::Acoustic.key_params(72), MAX_AP, MAX_BQ, 0.0);
            v.strike(5.6);
            v.pitch_remaining = 5280;
            for i in 0..48 {
                let energy = if ring || i < 12 { 32.0 * gain * gain } else { 0.0 };
                v.account(energy, 32, 0.0);
            }
            v.tension_delay_reduction()
        };
        let sustained = measure(1.0, true);
        assert!(sustained > 0.0);
        assert_eq!(sustained, measure(0.5, true));
        assert!(measure(1.0, false) < sustained * 0.02);
    }

    #[test]
    fn concert_voicing_is_latched_at_strike_and_composes_with_decay() {
        let mut piano = Engine::with_unison(48_000.0, Unison::Acoustic);
        let key = 60 - MIDI_LO;
        piano.note_on(60, 0.65);
        let original_mass = piano.voices[key].hammer.mass;
        let original_lever = piano.voices[key].sc;
        piano.set_concert_grand(ConcertGrand::ModelD);
        assert_eq!(piano.voices[key].sc, original_lever);
        assert_eq!(piano.voices[key].hammer.mass, original_mass);
        piano.note_on(60, 0.65);
        assert!(piano.voices[key].hammer.mass > original_mass);
        assert!(piano.voices[key].sc.iter().sum::<f64>() < original_lever.iter().sum());
        let sustained = piano.voices[key].decay_gain;
        assert!(sustained > 1.0);
        piano.set_decay(0.8);
        assert!(piano.voices[key].decay_gain < sustained);
        piano.set_concert_grand(ConcertGrand::F1);
        piano.set_decay(1.0);
        piano.note_on(60, 0.65);
        assert_eq!(piano.voices[key].hammer.mass, original_mass);
        assert_eq!(piano.voices[key].sc, original_lever);
        assert_eq!(piano.voices[key].decay_gain, 1.0);
    }
}
