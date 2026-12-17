//! The instrument: 88 keys, sustain pedal, soundboard, room.
//!
//! Strings and soundboard are solved together, sample by sample. With the
//! bridge-point velocities `v` (one per zone), the waves `a` arriving from
//! the strings and the board's admittance split into its instantaneous part
//! `Y` and its history `h`:
//!
//! ```text
//!   F = 2 S - K v          force of the strings on the bridge (S = sum c Z w a)
//!   v = h + Y F            soundboard
//!   =>  v = (I + Y K)^-1 (h + 2 Y S)
//! ```
//!
//! Decay rates, two-stage decay, beating and sympathetic resonance all follow
//! from this coupling; none of them is imposed separately.
//!
//! The work is done in chunks of up to 32 samples. Within a chunk the
//! strings run ahead of the bridge as far as their length allows (see
//! `bank.rs`), the bridge and the soundboard are solved sample by sample,
//! and everything behind them (timbre correction, mixing, room) is computed
//! for the whole chunk at once.

use crate::bank::{Acc, Bank, CHUNK, KPB};
use crate::cabinet::Cabinet;
use crate::concert::{ConcertGrand, PICKUP_CROSSOVERS_HZ};
use crate::damper::FeltNoise;
use crate::design::*;
use crate::equalizer::Equalizer;
use crate::leveling::Leveling;
use crate::lid::Lid;
use crate::room::{RoomReverb, NF};
use crate::soundboard::{Soundboard, NOUT};
use crate::structure::Structure;
use crate::string_scale;
use crate::voice::{Voice, LEVER_STEP};
use std::sync::Arc;

pub const MAX_BLOCK: usize = 4096;

/// Peak magnitudes at three points in the coupled physical model.
#[derive(Default)]
#[repr(C)]
pub struct SignalPeaks {
    pub string_drive: f32,
    pub bridge_motion: f32,
    pub soundboard_radiation: f32,
}

const _: () = assert!(CHUNK == LEVER_STEP && NKEYS % KPB == 0);
/// Fraction of the tension change that acts on the board (down-bearing
/// angle and rocking of the bridge).
const LONG_COUPLING: f64 = 0.06;
/// Key bed shock per unit hammer velocity [N s/m], as transmitted to the board.
const KNOCK_FORCE: f64 = 0.8;

/// Corner of the unbaffled-board roll-off [Hz]: close microphones / room feeds.
const DIP_HZ_MIC: f64 = 55.0;
const DIP_HZ_FAR: f64 = 100.0;

/// Fraction of the bridge-induced pitch shift that the tuning removes.
const TUNE_COMP: f64 = 0.75;
/// Largest pitch pull by the bridge that a key may have [cents].
const MAX_PULL: f64 = 3.0;
/// Largest decay rate of a fundamental relative to the key's nominal rate.
const MAX_F1_RATE: f64 = 1.3;

/// The room is fed mostly with the strings' own tone and only in part with
/// the board's radiation in the distant directions. That radiation has the
/// same gaps and peaks from key to key as the sound at the microphones,
/// but at other keys: fed with it alone, the room is as loud as the note
/// itself on single keys, which after a short key press sounds as if the
/// pedal were down. (Levels chosen to keep the average room level.)
const ROOM_BOARD: f64 = 0.4;
const ROOM_STRINGS: f64 = 0.9;

/// At most this many keys compute their longitudinal force at once.
const MAX_LONG: usize = 16;

const WAKE_PER_CHUNK: usize = 4;

/// Lever of strings that only ring along (dampers up, not struck since they
/// last came to rest), relative to the lever they have once their key is
/// struck. All strings of a bridge region share two bridge points here, so
/// every string feels the full motion that any other one causes; on the
/// instrument each string has its own place on the bridge. At 1 the strings
/// next to a repeated key (and those tuned to a soundboard resonance) pick
/// up enough of every strike to be heard as a second pitch; see
/// `docs/experiments/10-pedal-repetition.md` (`repeat scan`).
const SYMPATHETIC_LEVER: f64 = 0.35;

/// Fastest hammer the levelling table may ask for [m/s].
pub const MAX_HAMMER_V: f64 = 16.0;

type Mat = [[f64; NZONES]; NZONES];

pub struct Engine {
    pub fs: f64,
    pub voices: Vec<Voice>,
    /// The strings of the keys, four keys per bank.
    banks: Vec<Bank>,
    active: Vec<usize>,
    pub board: Soundboard,
    structure: Structure,
    room: RoomReverb,
    pub out_l: Vec<f32>,
    pub out_r: Vec<f32>,
    pedal: f64,
    pedal_travel: f64,
    pedal_exponent: f64,
    pedal_start: f64,
    pedal_full: f64,
    sostenuto_down: bool,
    sostenuto_keys: [bool; NKEYS],
    pub touch_exponent: f64,
    pub stereo_width: f64,
    pub velocity_range: [f64; 2],
    pub audience_mix: f64,
    pickup_state: [[f32; 3]; 2],
    pickup_coeff: [f32; 3],
    equalizer: Equalizer,
    key_levels: [f64; NKEYS],
    /// Master output gain.
    pub gain: f64,
    /// Extra low-mid radiation and pedal-tail pickup for quiet listening (0..1).
    pub quiet_mix: f64,
    concert_grand: ConcertGrand,
    pickup_gain: [f32; 4],
    pickup_ramp_left: usize,
    /// How much of the soundboard motion the strings feel (1 = physical).
    pub sympathetic: f64,
    /// With the pedal down, let all 88 keys' strings resonate.
    pub pedal_resonance: bool,
    /// Producer-side backpressure for standalone MIDI playback only.
    pub conserve_passive_strings: bool,
    /// Level of the room (reflections + reverberation), 1 = as computed for the room.
    pub room_amount: f64,
    /// Level of the key bed shock (1 = nominal).
    pub knock: f64,
    pub release_noise: f64,
    pub soft_pedal_depth: f64,
    pub pedal_noise: f64,
    damper_motion: bool,
    damper_friction: FeltNoise,
    soft_motion: bool,
    noise_seed: u32,
    /// Level of the longitudinal string force (1 = nominal).
    pub longitudinal: f64,
    idle: bool,
    dirty: bool,
    /// Voices waiting to join the computation (a few per chunk, so that
    /// waking all strings at once does not produce a load spike).
    pending: Vec<usize>,
    k_mat: Mat,
    p_mat: Mat,
    q_mat: Mat,
    knock_buf: Vec<f32>,
    knock_pos: usize,
    knock_left: usize,
    mech_l: Vec<f32>,
    mech_r: Vec<f32>,
    mech_pos: usize,
    mech_left: usize,
    /// Per-key loudness levelling table and its switch.
    leveling_table: Leveling,
    pub leveling: bool,
    max_ap: usize,
    max_bq: usize,
    unison: Unison,
    initial_grand: ConcertGrand,
    /// Hammer hardness factor (kept to restore it on a rebuilt key).
    hardness: f64,
    decay: f64,
    /// Alternate string setups built before the audio callback starts.
    voicings: Vec<Vec<Option<Voice>>>,
    installed_voicing: [usize; NKEYS],
    selected_voicing: usize,
    /// Extra outer-string tuning spread (0..1 represents 0..10 cents).
    string_detune: f64,
    /// Offset from the nominal hammer position as a fraction of speaking length.
    strike_shift: f64,
    tuning: Tuning,
    pitch_ratios: [f64; NKEYS],
    /// Hammer velocity of the latest strike [m/s] (diagnostics).
    pub last_hammer_velocity: f64,
    /// Level of the strings' direct radiation (1 = as voiced, see `voicing.rs`).
    pub direct: f64,
    /// What the room is fed with: the board's distant radiation and the
    /// strings' own tone (see `ROOM_BOARD`).
    pub room_modal: f64,
    pub room_tone: f64,
    /// Level of the soundboard's sound at the microphones (1; diagnostics).
    pub board_out: f64,
    /// Reinforcement of the soundboard's low-mid radiation (0..1).
    pub body: f64,
    pub cabinet_amount: f64,
    pub cabinet_bands: [f64; 3],
    cabinet: Cabinet,
    pub lid_amount: f64,
    pub lid_opening: f64,
    pub duplex_amount: f64,
    lid: Lid,
    pub brightness: f64,
    warmth: f64,
    attack_grain: f64,
    warmth_mix: f32,
    warmth_slew: f32,
    warmth_low_pass: f32,
    warmth_low: [f32; 2],
    body_coefficients: [f32; 3],
    body_state: [[f32; 3]; 2],
    /// Level of the per-key timbre correction (1 = as in the table, see
    /// `morph.rs`; 0 = the model alone).
    pub morph: f64,
    /// Low-frequency roll-off of the radiation, per receiver (see `process`).
    dip_c: [f32; NOUT],
    dip_s: [f32; NOUT],
    // work space of a chunk
    acc: Acc,
    /// Bridge velocities [zone][sample].
    vz: [[f32; CHUNK]; NZONES],
    /// Soundboard radiation [receiver][sample].
    rad: [[f32; CHUNK]; NOUT],
}

#[inline]
fn soft_clip(x: f32) -> f32 {
    let a = x.abs();
    if a <= 0.8 {
        x
    } else {
        x.signum() * (0.8 + 0.2 * ((a - 0.8) / 0.2).tanh())
    }
}

fn invert(mut a: Mat) -> Mat {
    let mut inv = [[0.0; NZONES]; NZONES];
    for i in 0..NZONES {
        inv[i][i] = 1.0;
    }
    for c in 0..NZONES {
        let mut p = c;
        for r in c + 1..NZONES {
            if a[r][c].abs() > a[p][c].abs() {
                p = r;
            }
        }
        a.swap(c, p);
        inv.swap(c, p);
        let d = 1.0 / a[c][c];
        for j in 0..NZONES {
            a[c][j] *= d;
            inv[c][j] *= d;
        }
        for r in 0..NZONES {
            if r != c {
                let f = a[r][c];
                if f != 0.0 {
                    for j in 0..NZONES {
                        a[r][j] -= f * a[c][j];
                        inv[r][j] -= f * inv[c][j];
                    }
                }
            }
        }
    }
    inv
}

impl Engine {
    pub fn new(fs: f64) -> Engine {
        Self::with_options(fs, MAX_AP, MAX_BQ)
    }

    pub fn with_options(fs: f64, max_ap: usize, max_bq: usize) -> Engine {
        Self::with_unison_options(fs, max_ap, max_bq, Unison::Reference, ConcertGrand::F1)
    }

    pub fn with_unison(fs: f64, unison: Unison) -> Engine {
        Self::with_unison_options(fs, MAX_AP, MAX_BQ, unison, ConcertGrand::F1)
    }

    /// Prepare one concert scale at construction for a fixed instrument route.
    pub fn with_concert_grand(fs: f64, grand: ConcertGrand) -> Engine {
        Self::with_unison_options(fs, MAX_AP, MAX_BQ, Unison::Acoustic, grand)
    }

    fn with_unison_options(fs: f64, max_ap: usize, max_bq: usize, unison: Unison, grand: ConcertGrand) -> Engine {
        let board = Soundboard::for_unison(fs, unison);
        let voices: Vec<Voice> = (MIDI_LO..MIDI_LO + NKEYS)
            .map(|midi| Self::build_voice(&board, fs, max_ap, max_bq,
                crate::sustain::correction(midi), unison.key_params_for(midi, grand), None))
            .collect();
        // Reserve delay space for the lowest pitch, including temperament,
        // stretch and unison offsets.
        let period = |i: usize| (1.06 * fs / (voices[i].key.f1 * A4_MIN / A4_DEFAULT)).ceil() as usize;
        let capacity = |i: usize| {
            let strings = voices[i].n_strings();
            if unison == Unison::Acoustic {
                let midi = i + MIDI_LO;
                ConcertGrand::ALL.iter().map(|&grand| string_scale::struck_strings(grand, midi))
                    .fold(strings, usize::max)
            } else {
                strings
            }
        };
        let mut banks: Vec<Bank> = (0..NKEYS / KPB)
            .map(|b| Bank::new(fs, std::array::from_fn(|k| period(b * KPB + k)), std::array::from_fn(|k| capacity(b * KPB + k))))
            .collect();
        for (b, bank) in banks.iter_mut().enumerate() {
            bank.set_zones(voices[b * KPB..(b + 1) * KPB].iter().map(|v| v.zone).min().unwrap());
        }
        for (i, v) in voices.iter().enumerate() {
            banks[i / KPB].install(i % KPB, v, false);
        }
        let klen = ((0.02 * fs) as usize).next_power_of_two();
        let mut structure = Structure::new(fs);
        structure.select(grand, 0);
        Engine {
            fs,
            voices,
            banks,
            structure,
            active: Vec::with_capacity(NKEYS),
            board,
            room: RoomReverb::new(fs),
            out_l: vec![0.0; MAX_BLOCK],
            out_r: vec![0.0; MAX_BLOCK],
            pedal: 0.0,
            pedal_travel: 0.0,
            pedal_exponent: 1.0,
            pedal_start: 0.0,
            pedal_full: 1.0,
            sostenuto_down: false,
            sostenuto_keys: [false; NKEYS],
            touch_exponent: 1.0,
            stereo_width: 1.0,
            velocity_range: [1.0 / 127.0, 1.0],
            audience_mix: 0.0,
            pickup_state: [[0.0; 3]; 2],
            pickup_coeff: PICKUP_CROSSOVERS_HZ.map(|hz| -(-std::f64::consts::TAU * hz / fs).exp_m1() as f32),
            equalizer: Equalizer::default(),
            key_levels: [1.0; NKEYS],
            gain: 0.013,
            quiet_mix: 0.0,
            concert_grand: grand,
            pickup_gain: grand.pickup(),
            pickup_ramp_left: 0,
            sympathetic: 1.0,
            pedal_resonance: true,
            conserve_passive_strings: false,
            room_amount: 0.30,
            knock: 1.0,
            release_noise: 1.0,
            soft_pedal_depth: 1.0,
            pedal_noise: 0.0,
            damper_motion: false,
            damper_friction: FeltNoise::new(fs),
            soft_motion: false,
            noise_seed: 0x7A39B321,
            longitudinal: 1.0,
            idle: true,
            dirty: true,
            pending: Vec::with_capacity(NKEYS),
            k_mat: [[0.0; NZONES]; NZONES],
            p_mat: [[0.0; NZONES]; NZONES],
            q_mat: [[0.0; NZONES]; NZONES],
            knock_buf: vec![0.0; klen],
            knock_pos: 0,
            knock_left: 0,
            mech_l: vec![0.0; klen],
            mech_r: vec![0.0; klen],
            mech_pos: 0,
            mech_left: 0,
            leveling_table: Leveling::for_unison(fs, unison),
            leveling: true,
            max_ap,
            max_bq,
            unison,
            initial_grand: grand,
            hardness: 1.0,
            decay: 1.0,
            voicings: Vec::new(),
            installed_voicing: [4; NKEYS],
            selected_voicing: 4,
            string_detune: 0.0,
            strike_shift: 0.0,
            tuning: Tuning::default(),
            pitch_ratios: [1.0; NKEYS],
            last_hammer_velocity: 0.0,
            direct: 1.0,
            room_modal: ROOM_BOARD,
            room_tone: ROOM_STRINGS,
            board_out: 1.0,
            body: 0.0,
            brightness: 0.0,
            cabinet_amount: 0.0,
            cabinet_bands: [1.0; 3],
            cabinet: Cabinet::new(fs),
            lid_amount: 0.0,
            lid_opening: 1.0,
            duplex_amount: 0.0,
            lid: Lid::new(fs),
            warmth: 0.0,
            attack_grain: 0.0,
            warmth_mix: 0.0,
            warmth_slew: -(-1.0 / (0.025 * fs)).exp_m1() as f32,
            warmth_low_pass: -(-std::f64::consts::TAU * 3_600.0 / fs).exp_m1() as f32,
            warmth_low: [0.0; 2],
            body_coefficients: [85.0, 740.0, 1_800.0].map(|hz| {
                (1.0 - (-2.0 * std::f64::consts::PI * hz / fs).exp()) as f32
            }),
            body_state: [[0.0; 3]; 2],
            morph: 1.0,
            dip_c: std::array::from_fn(|c| {
                let fc = if c < 2 { DIP_HZ_MIC } else { DIP_HZ_FAR };
                (1.0 - (-2.0 * std::f64::consts::PI * fc / fs).exp()) as f32
            }),
            dip_s: [0.0; NOUT],
            acc: Acc::new(),
            vz: [[0.0; CHUNK]; NZONES],
            rad: [[0.0; CHUNK]; NOUT],
        }
    }

    /// One key's strings and their lever on the bridge. `sustain`: the
    /// key's (prompt, after) multipliers on its nominal decay rates, see
    /// `sustain.rs`.
    fn build_voice(board: &Soundboard, fs: f64, max_ap: usize, max_bq: usize, sustain: (f64, f64), mut k: KeyParams, hammer_table: Option<Arc<[f64]>>) -> Voice {
        // Lever ratio between the key's strings and the board, chosen so
        // that the in-phase motion of the unison loses energy to the board at
        // the key's nominal rate on average. The actual rate of each partial
        // follows the board's admittance at that frequency.
        let midi = k.midi;
        // (the mistuning of the unison stays that of the nominal rates)
        let extra = sustain.0 * (k.rate_prompt - k.rate_after);
        // Give the treble core more time to ring without changing the
        // prompt loss into the board or the hammer's contact duration.
        let treble_weight = k.treble_weight;
        k.rate_after *= sustain.1 * (1.0 - 0.34 * treble_weight);
        k.rate_prompt = k.rate_after + extra;
        // Add a small frequency-dependent string loss in the treble so
        // upper partials fall away faster than the tonal core.
        k.b3 *= 1.0 + 0.95 * treble_weight;
        let (zone, zf) = bridge_zone(k.midi);
        let mut sc = [0.0; NZONES];
        sc[zone] = 1.0 - zf;
        sc[zone + 1] = zf;
        let f_lo = (0.8 * k.f1).min(5000.0);
        let f_hi = (6.0 * k.f1).min(9000.0).max(1.5 * f_lo);
        // (No correction here for a fundamental that sits on a board
        // resonance: such a note speaks loudly and dies quickly. What that
        // does to the length of the note is evened out by `sustain`.)
        let g = board.mean_conductance(&sc, f_lo, f_hi, fs);
        let kappa = k.z * k.n_struck as f64;
        let mut c = (extra / (8.686 * 2.0 * kappa * g * k.f1)).sqrt().clamp(0.15, 1.5);
        // The bridge is not rigid: the unison's in-phase mode sees the
        // reflection (1 - a) / (1 + a), a = kappa c^2 Y(f1), whose phase
        // detunes it by 275.5 arg(..) cents (-551 kappa c^2 Im(Y) to
        // first order). Near a board resonance that pull gets large;
        // there the lever is shortened until it is at most
        // `MAX_PULL` cents (the note still speaks louder and shorter than
        // its neighbours, but its pitch does not sag during the decay).
        let (re, im) = board.admittance(&sc, k.f1, fs);
        let pull = |c: f64| {
            let (ar, ai) = (kappa * c * c * re, kappa * c * c * im);
            // arg((1 - a) / (1 + a))
            275.5 * ((-ai).atan2(1.0 - ar) - ai.atan2(1.0 + ar))
        };
        // Likewise the fundamental may lose energy to the board at most
        // `MAX_F1_RATE` times faster than the key's nominal rate: beyond
        // that the string and the board resonance merge into one mode.
        let f1_rate = |c: f64| 8.686 * 2.0 * kappa * c * c * re * k.f1;
        let mut shift = pull(c);
        for _ in 0..60 {
            if shift.abs() <= MAX_PULL && f1_rate(c) <= MAX_F1_RATE * extra {
                break;
            }
            c *= 0.97;
            shift = pull(c);
        }
        let mut v = Voice::with_hammer_table(fs, k, max_ap, max_bq, -TUNE_COMP * shift, hammer_table);
        v.direct_g = crate::voicing::direct_gain(midi) * direct_share(midi) * (1.0 + 0.85 * treble_weight);
        if v.key.front_support != FrontSupport::Rigid {
            // Retain the body of the middle strings as the prompt pickup fades.
            v.direct_g += interp(midi as f64, &[(46.0, 0.0), (54.0, 0.38),
                (60.0, 0.58), (66.0, 0.68), (72.0, 0.32), (78.0, 0.0)], false);
        }
        v.set_morph(fs, &crate::morph::gains(midi, fs));
        v.set_coupling(c);
        v.set_sympathetic_lever(SYMPATHETIC_LEVER);
        v
    }

    /// Prepare the concert scales and bounded stiffness/unison combinations
    /// before the render thread starts.
    pub fn prepare_voicings(&mut self) {
        if !self.voicings.is_empty() {
            return;
        }
        let grands = if self.unison == Unison::Acoustic {
            ConcertGrand::ALL.as_slice()
        } else {
            &ConcertGrand::ALL[..1]
        };
        // Each worker shares immutable hammer tables with the existing voices.
        let engine = &*self;
        self.voicings = std::thread::scope(|scope| {
            let workers: Vec<_> = grands.iter()
                .flat_map(|&grand| (0..3).map(move |stiffness| (grand, stiffness)))
                .map(|(grand, stiffness)| scope.spawn(move || engine.prepare_stiffness(grand, stiffness)))
                .collect();
            workers.into_iter().flat_map(|worker| worker.join().expect("string setup")).collect()
        });
        self.installed_voicing.fill(9 * self.initial_grand as usize + 4);
    }

    fn prepare_stiffness(&self, grand: ConcertGrand, stiffness: usize) -> Vec<Vec<Option<Voice>>> {
        (0..3).map(|unison| {
            (MIDI_LO..MIDI_LO + NKEYS).map(|midi| {
                if grand == self.initial_grand && stiffness == 1 && unison == 1 {
                    return None;
                }

                let mut key = self.unison.key_params_for(midi, grand);
                key.b_inh *= [0.72, 1.0, 1.35][stiffness];
                if key.n_struck > 1 {
                    let detune = &mut key.detune[..key.n_struck];
                    let center = detune.iter().sum::<f64>() / detune.len() as f64;
                    for cents in detune {
                        *cents = center + (*cents - center) * [0.0, 1.0, 1.85][unison];
                    }
                }
                Some(Self::build_voice(&self.board, self.fs, self.max_ap, self.max_bq,
                    crate::sustain::correction(midi), key, Some(self.voices[midi - MIDI_LO].hammer_table())))
            }).collect()
        }).collect()
    }

    pub fn select_voicing(&mut self, stiffness: usize, unison: usize) {
        if !self.voicings.is_empty() && stiffness < 3 && unison < 3 {
            self.selected_voicing = stiffness * 3 + unison;
        }
    }

    pub fn set_string_detune(&mut self, amount: f64) {
        if amount.is_finite() {
            self.string_detune = amount.clamp(0.0, 1.0);
        }
    }

    pub fn set_strike_shift(&mut self, shift: f64) {
        if shift.is_finite() {
            self.strike_shift = shift.clamp(-0.04, 0.04);
        }
    }

    fn selected_setup(&self) -> usize {
        let model_offset = if self.unison == Unison::Acoustic && !self.voicings.is_empty() {
            9 * self.concert_grand as usize
        } else {
            0
        };
        model_offset + self.selected_voicing
    }

    fn apply_voicing(&mut self, idx: usize, light: bool) {
        let old_setup = self.installed_voicing[idx];
        let new_setup = self.selected_setup();
        if old_setup == new_setup {
            self.set_design(idx, light);
            return;
        }
        let voice = self.voicings[new_setup][idx].take().expect("prepared string setup");
        let mut old = std::mem::replace(&mut self.voices[idx], voice);
        let voice = &mut self.voices[idx];
        voice.held = old.held;
        voice.keep_alive = old.keep_alive;
        voice.active = old.active;
        let light = light && voice.has_light_design;
        voice.is_light = light;
        voice.set_hardness(self.hardness);
        voice.set_decay(self.decay);
        voice.set_damper_pedal(if self.sostenuto_keys[idx] { 1.0 } else { self.pedal });
        old.reset();
        self.voicings[old_setup][idx] = Some(old);
        self.installed_voicing[idx] = new_setup;
        self.banks[idx / KPB].install(idx % KPB, voice, light);
        self.dirty = true;
    }

    /// Rebuild one key with other sustain multipliers than the table's
    /// (for `gen_sustain`). Silences the instrument; the hammer hardness of
    /// the key goes back to nominal.
    pub fn set_key_sustain(&mut self, midi: usize, sustain: (f64, f64)) {
        self.all_off();
        let i = midi - MIDI_LO;
        let key = self.unison.key_params_for(midi, self.initial_grand);
        self.voices[i] = Self::build_voice(&self.board, self.fs, self.max_ap, self.max_bq, sustain, key, None);
        self.banks[i / KPB].install(i % KPB, &self.voices[i], false);
    }

    /// Direct radiation gain of one key other than the table's (for
    /// `gen_voicing`).
    pub fn set_key_direct(&mut self, midi: usize, g: f64) {
        self.voices[midi - MIDI_LO].direct_g = g;
    }

    /// Timbre correction gains of one key other than the table's (for
    /// `gen_morph`).
    pub fn set_key_morph(&mut self, midi: usize, gains: &[[f64; 4]]) {
        self.voices[midi - MIDI_LO].set_morph(self.fs, gains);
    }

    /// Retune A4 independently of stretch and temperament.
    pub fn set_reference_pitch(&mut self, hz: f64) {
        self.set_tuning(hz, self.tuning.stretch, self.tuning.temperament);
    }

    /// Schedule a new tuning for the next strike and for silent strings.
    /// Existing dispersion and unison voicings stay available during automation.
    pub fn set_tuning(&mut self, a4: f64, stretch: f64, temperament: Temperament) {
        if !a4.is_finite() || !stretch.is_finite() {
            return;
        }
        let tuning = Tuning {
            a4: a4.clamp(A4_MIN, A4_MAX),
            stretch: stretch.clamp(0.0, 2.0),
            temperament,
        };
        if self.tuning != tuning {
            self.tuning = tuning;
            self.pitch_ratios = std::array::from_fn(|i| tuning.ratio(i + MIDI_LO));
        }
    }

    fn activate(&mut self, idx: usize, strike_shift: f64) {
        self.banks[idx / KPB].tune_strings(
            idx % KPB, &self.voices[idx], self.pitch_ratios[idx], self.string_detune, strike_shift,
        );
        if !self.active.contains(&idx) {
            self.voices[idx].active = true;
            self.banks[idx / KPB].set_active(idx % KPB, true);
            self.active.push(idx);
            self.dirty = true;
        }
        self.idle = false;
        self.board.quiet = false;
    }

    /// Which strings the bank computes for the key: the full design (the
    /// key is struck) or the cheaper one of strings that only ring along.
    /// Changing it brings the strings to rest.
    fn set_design(&mut self, idx: usize, light: bool) {
        let v = &mut self.voices[idx];
        let light = light && v.has_light_design;
        if v.is_light != light {
            v.is_light = light;
            self.banks[idx / KPB].install(idx % KPB, v, light);
        }
    }

    /// Activate later, spread over the coming chunks.
    fn activate_soon(&mut self, idx: usize) {
        if self.conserve_passive_strings { return; }
        if !self.active.contains(&idx) && !self.pending.contains(&idx) {
            self.pending.push(idx);
        }
        self.idle = false;
        self.board.quiet = false;
    }

    /// Bridge loading by the active strings changed: refresh the solver.
    fn refresh(&mut self) {
        let mut k = [[0.0; NZONES]; NZONES];
        for &i in &self.active {
            let v = &self.voices[i];
            for a in 0..2 {
                for b in 0..2 {
                    k[v.zone + a][v.zone + b] += v.k_bridge * v.sc[a] * v.sc[b];
                }
            }
        }
        let y: Mat = std::array::from_fn(|i| std::array::from_fn(|j|
            self.board.y_inst[i][j] + self.structure.y_inst[i][j]));
        let mut m = [[0.0; NZONES]; NZONES];
        for i in 0..NZONES {
            for j in 0..NZONES {
                m[i][j] = if i == j { 1.0 } else { 0.0 };
                for l in 0..NZONES {
                    m[i][j] += y[i][l] * k[l][j];
                }
            }
        }
        let p = invert(m);
        let mut q = [[0.0; NZONES]; NZONES];
        for i in 0..NZONES {
            for j in 0..NZONES {
                for l in 0..NZONES {
                    q[i][j] += 2.0 * p[i][l] * y[l][j];
                }
            }
        }
        self.k_mat = k;
        self.p_mat = p;
        self.q_mat = q;
        self.dirty = false;
    }

    /// Release or pedal shock: a short force pulse into the case.
    fn add_knock(&mut self, amp: f64, secs: f64) {
        let n = ((secs * self.fs) as usize).clamp(4, self.knock_buf.len() - 1);
        let mask = self.knock_buf.len() - 1;
        for i in 0..n {
            let w = 0.5 - 0.5 * (2.0 * std::f64::consts::PI * (i as f64 + 0.5) / n as f64).cos();
            self.knock_buf[(self.knock_pos + i) & mask] += (amp * w) as f32;
        }
        self.knock_left = self.knock_left.max(n);
        self.idle = false;
        self.board.quiet = false;
    }

    fn add_texture(&mut self, level: f64, seconds: f64, low_hz: f64, high_hz: f64, pan: f64) {
        if level <= 0.0 {
            return;
        }
        let samples = ((seconds * self.fs) as usize).clamp(4, self.mech_l.len() - 1);
        let mask = self.mech_l.len() - 1;
        let [slow, fast] = [low_hz, high_hz].map(|hz| 1.0 - (-std::f64::consts::TAU * hz / self.fs).exp());
        let pan = pan.clamp(-1.0, 1.0);
        let gl = (0.5 * (1.0 - pan)).sqrt();
        let gr = (0.5 * (1.0 + pan)).sqrt();
        let (mut low, mut high) = (0.0, 0.0);
        for i in 0..samples {
            self.noise_seed ^= self.noise_seed << 13;
            self.noise_seed ^= self.noise_seed >> 17;
            self.noise_seed ^= self.noise_seed << 5;
            let sample = f64::from(self.noise_seed) / f64::from(u32::MAX) * 2.0 - 1.0;
            low += slow * (sample - low);
            high += fast * (sample - high);
            let age = i as f64 / samples as f64;
            let envelope = (age * 16.0).min(1.0) * (1.0 - age).powi(2);
            let value = level * (high - low) * envelope;
            let slot = (self.mech_pos + i) & mask;
            self.mech_l[slot] += (value * gl) as f32;
            self.mech_r[slot] += (value * gr) as f32;
        }
        self.mech_left = self.mech_left.max(samples);
        self.idle = false;
    }

    pub fn set_soft_pedal_motion(&mut self, down: bool) {
        if self.soft_motion != down {
            self.soft_motion = down;
            self.add_texture(self.pedal_noise * 0.25, 0.016, 70.0, 380.0, -0.25);
        }
    }

    /// `vel` in 0..1.
    pub fn note_on(&mut self, midi: usize, vel: f64) {
        self.note_on_with_soft_pedal(midi, vel, false);
    }

    pub fn note_on_with_soft_pedal(&mut self, midi: usize, vel: f64, soft: bool) {
        if !(MIDI_LO..MIDI_LO + NKEYS).contains(&midi) {
            return;
        }
        // The levelling table sits between the player and the model: it
        // only rescales the requested hammer velocity.
        let input = ((127.0 * vel - 1.0) / 126.0).clamp(0.0, 1.0);
        let [lo, hi] = self.velocity_range;
        let vel = lo + (hi - lo) * input.powf(self.touch_exponent);
        let scale = if self.leveling { self.leveling_table.scale(midi, vel) } else { 1.0 };
        // The key bed shock goes with how fast the key was pressed, not
        // with what the levelling makes of it for this key's hammer.
        let v_key = hammer_velocity(vel);
        self.strike_with_pedal(midi, (v_key * scale).min(MAX_HAMMER_V), v_key, soft);
    }

    /// Strike `midi` with hammer velocity `v0` [m/s].
    pub fn strike(&mut self, midi: usize, v0: f64) {
        self.strike_key(midi, v0, v0);
    }

    /// Strike `midi` with hammer velocity `v0` [m/s]; `v_key`: nominal
    /// hammer velocity of the key press (key bed shock).
    pub fn strike_key(&mut self, midi: usize, v0: f64, v_key: f64) {
        self.strike_with_pedal(midi, v0, v_key, false);
    }

    /// Soften the felt on new strikes and blend the radiation while notes ring.
    pub fn set_warmth(&mut self, amount: f64) {
        self.warmth = amount;
        if self.idle {
            self.warmth_mix = amount as f32;
        }
    }

    /// Felt-contact texture latched when the hammer begins its stroke.
    pub fn set_attack_grain(&mut self, amount: f64) {
        if amount.is_finite() {
            self.attack_grain = amount.clamp(0.0, 1.0);
        }
    }

    fn strike_with_pedal(&mut self, midi: usize, v0: f64, v_key: f64, soft: bool) {
        if !(MIDI_LO..MIDI_LO + NKEYS).contains(&midi) {
            return;
        }
        let idx = midi - MIDI_LO;
        // An overlapping event during the first blow keeps the key held.
        // The next stroke can begin once the hammer clears the strings.
        if !self.voices[idx].can_strike() {
            self.voices[idx].hold_key();
            return;
        }
        self.last_hammer_velocity = v0;
        let ringing = self.voices[idx].active && matches!(self.unison, Unison::Acoustic);
        self.apply_voicing(idx, false);
        let treble_weight = self.voices[idx].key.treble_weight;
        // Balance the upper bass across the bridge break, tapering at both
        // ends. This trims string excitation independently of the key-bed shock.
        let bass_gain = match self.unison {
            Unison::Acoustic => interp(midi as f64,
                &[(21.0, 1.08), (33.0, 1.34), (44.0, 1.39), (48.0, 1.30), (55.0, 1.0)], false),
            Unison::Reference => 1.0,
        };
        let soft_depth = if soft { self.soft_pedal_depth } else { 0.0 };
        let mut strike = self.concert_grand.strike(midi, v_key);
        // Ease the felt more on light strokes and retain the treble's impact.
        let force = (v_key / 5.6).clamp(0.0, 1.0);
        let middle = self.voices[idx].key.middle_weight;
        let projection = 1.0 + middle * (0.16 + 0.28 * (1.0 - force));
        self.voices[idx].excitation_gain = self.key_levels[idx] * bass_gain * projection;
        let felt_level = self.knock * (1.0 - 0.48 * treble_weight) * (1.0 - 0.45 * soft_depth);
        self.voices[idx].set_contact_texture(felt_level * (self.fs / 48_000.0).sqrt(), self.attack_grain, force);
        strike.felt *= 1.0 - self.warmth * (0.24 - 0.08 * treble_weight) * (1.0 - 0.30 * force);
        if matches!(self.unison, Unison::Acoustic) {
            // Gentle blows deform the soft outer felt. As the hammer reaches
            // its denser core, compress the contact time continuously.
            let compliance = interp(midi as f64, &[(35.0, 0.0), (45.0, 0.24),
                (54.0, 0.48), (60.0, 0.57), (67.0, 0.60), (73.0, 0.36),
                (79.0, 0.0)], false);
            let compression = force / (force + 0.34);
            strike.felt *= 1.0 - compliance * (1.0 - 0.91 * compression);
        }
        self.voices[idx].set_strike_voicing(strike, self.decay);
        let treble = 1.0 - 0.22 * ((midi as f64 - 84.0) / 24.0).clamp(0.0, 1.0);
        let action_gain = self.knock * KNOCK_FORCE * treble * (1.0 - 0.46 * treble_weight)
            * self.key_levels[idx];
        self.voices[idx].strike_with_pedal(v0, v_key, soft_depth, action_gain);
        self.activate(idx, self.strike_shift);
        if ringing {
            // Read after tuning. Incompatible string designs have already
            // cleared their delay lines, while compatible ones keep ringing.
            let displacement = self.banks[idx / KPB].strike_displacement(idx % KPB);
            self.voices[idx].resume_strings(displacement);
        }
        // the strike may have changed the key's lever (`SYMPATHETIC_LEVER`)
        self.dirty = true;
        for i in self.unison.first_undamped_note() - MIDI_LO..NKEYS {
            self.activate_soon(i);
        }
    }

    pub fn note_off(&mut self, midi: usize) {
        self.note_off_with_velocity(midi, 0.5);
    }

    /// MIDI key return speed, normalized to 0..1.
    pub fn note_off_with_velocity(&mut self, midi: usize, velocity: f64) {
        if !(MIDI_LO..MIDI_LO + NKEYS).contains(&midi) {
            return;
        }
        let v = &mut self.voices[midi - MIDI_LO];
        if !v.held {
            return;
        }
        let velocity = if velocity.is_finite() { velocity.clamp(0.0, 1.0) } else { 0.5 };
        let level = self.release_noise * KNOCK_FORCE * (0.4 + 1.2 * velocity);
        let acoustic = matches!(self.unison, Unison::Acoustic);
        v.release_key(velocity, if acoustic { 0.09 * level } else { 0.0 });
        let lift = if self.sostenuto_keys[midi - MIDI_LO] { 1.0 } else { self.pedal };
        v.set_damper_pedal(lift);
        // Acoustic dampers drive the board from their actual closing motion.
        if acoustic { return; }
        let has_damper = v.key.damper_t60 > 0.0;
        let legacy_motion = (v.string_motion() * 9.0).min(1.0);
        if self.release_noise > 0.0 {
            // Key return always excites the case. Felt landing contributes
            // only on damped strings, according to damper contact pressure.
            let contact = if has_damper { (1.0 - lift).powi(2) } else { 0.0 };
            self.add_knock(-0.09 * level, 0.003);
            if contact > 0.0 {
                self.add_knock(-0.12 * level * contact, 0.005);
                if legacy_motion > 0.0 {
                    let pan = ((midi - MIDI_LO) as f64 / (NKEYS - 1) as f64 - 0.5) * 0.85;
                    let grazing = if (0.10..0.70).contains(&self.pedal) { 1.0 } else { 0.45 };
                    self.add_texture(0.55 * level * legacy_motion * grazing * contact.sqrt(),
                                     0.014, 650.0, 4_200.0, pan);
                }
            }
        }
    }

    pub fn set_concert_grand(&mut self, grand: ConcertGrand) {
        if grand == self.concert_grand {
            return;
        }
        self.concert_grand = grand;
        if self.idle {
            self.pickup_gain = grand.pickup();
            self.pickup_ramp_left = 0;
        } else {
            // A held note can be compared without retriggering its hammer.
            self.pickup_ramp_left = (0.025 * self.fs).round().max(1.0) as usize;
        }
        self.structure.select(grand, self.pickup_ramp_left);
        self.dirty = true;
    }

    pub fn set_room_decay(&mut self, seconds: f64) {
        self.room.set_decay(seconds);
    }

    pub fn set_room_profile(&mut self, index: usize) {
        self.room.select(index);
    }

    pub fn set_eq_band(&mut self, band: usize, frequency: f64, db: f64, q: f64) {
        if band >= 3 || !frequency.is_finite() || !db.is_finite() || !q.is_finite() {
            return;
        }
        let frames = if self.idle { 0 } else { (0.020 * self.fs).round() as usize };
        self.equalizer.set(band, self.fs, frequency, db, q, frames);
    }

    pub fn set_key_level(&mut self, midi: usize, db: f64) {
        if (MIDI_LO..MIDI_LO + NKEYS).contains(&midi) && db.is_finite() {
            self.key_levels[midi - MIDI_LO] = 10.0_f64.powf(db.clamp(-6.0, 6.0) / 20.0);
        }
    }

    pub fn set_sostenuto(&mut self, down: bool, capture: bool) {
        if self.sostenuto_down == down { return; }
        self.sostenuto_down = down;
        for (latched, voice) in self.sostenuto_keys.iter_mut().zip(&mut self.voices) {
            *latched = down && capture && voice.held && voice.key.damper_t60 > 0.0;
            voice.set_damper_from_rail(if *latched { 1.0 } else { self.pedal });
        }
    }

    pub fn set_pedal_range(&mut self, start: f64, full: f64) {
        self.pedal_start = start.clamp(0.0, 0.49);
        self.pedal_full = full.clamp(0.51, 1.0);
        self.update_damper_lift();
    }

    fn calibrated_travel(&self) -> f64 {
        ((self.pedal_travel - self.pedal_start) / (self.pedal_full - self.pedal_start)).clamp(0.0, 1.0)
    }

    pub fn set_pedal(&mut self, down: bool) {
        self.set_pedal_position(if down { 1.0 } else { 0.0 });
    }

    /// Damper pedal travel (0 = seated, 1 = fully lifted).
    pub fn set_pedal_position(&mut self, position: f64) {
        if !position.is_finite() {
            return;
        }
        self.pedal_travel = position.clamp(0.0, 1.0);
        let moving = if self.damper_motion { self.pedal_travel > 0.05 } else { self.pedal_travel >= 0.12 };
        if moving != self.damper_motion {
            self.damper_motion = moving;
            let polarity = if moving { 1.0 } else { -1.0 };
            if self.pedal_noise > 0.0 {
                self.add_knock(polarity * self.pedal_noise * 0.08, 0.014);
                self.add_texture(self.pedal_noise * 0.35, 0.022, 55.0, 320.0, 0.0);
            }
        }
        self.update_damper_lift();
    }

    pub fn set_half_pedal_response(&mut self, position: f64) {
        self.pedal_exponent = 2.0_f64.powf(1.0 - 2.0 * position);
        self.update_damper_lift();
    }

    fn update_damper_lift(&mut self) {
        let position = self.calibrated_travel().powf(self.pedal_exponent);
        if position == self.pedal {
            return;
        }
        let engage = self.pedal == 0.0 && position > 0.0 && self.pedal_resonance;
        self.pedal = position;
        for i in 0..NKEYS {
            let voice = &mut self.voices[i];
            voice.set_damper_from_rail(if self.sostenuto_keys[i] { 1.0 } else { position });
            if position == 0.0 {
                voice.keep_alive = false;
            } else if engage {
                voice.keep_alive = true;
                self.activate_soon(i);
            }
        }
    }

    pub fn set_decay(&mut self, decay: f64) {
        if self.decay != decay {
            self.decay = decay;
            for voice in &mut self.voices { voice.set_decay(decay); }
        }
    }

    pub fn set_hardness(&mut self, h: f64) {
        self.hardness = h;
        for v in self.voices.iter_mut() {
            v.set_hardness(h);
        }
    }

    pub fn all_off(&mut self) {
        self.pedal = 0.0;
        self.pedal_travel = 0.0;
        self.damper_motion = false;
        self.damper_friction.reset();
        self.soft_motion = false;
        self.sostenuto_keys.fill(false);
        self.sostenuto_down = false;
        for (i, v) in self.voices.iter_mut().enumerate() {
            v.keep_alive = false;
            v.held = false;
            v.drop_damper();
            v.reset();
            let b = &mut self.banks[i / KPB];
            b.sync(i % KPB, v);
            b.clear_key(i % KPB);
            b.set_active(i % KPB, false);
        }
        self.active.clear();
        self.pending.clear();
        self.dirty = true;
        self.board.reset();
        self.structure.reset();
        self.room.reset();
        self.knock_buf.fill(0.0);
        self.knock_left = 0;
        self.mech_l.fill(0.0);
        self.mech_r.fill(0.0);
        self.mech_left = 0;
        // a stale filter state here would be heard as a thump on the next note
        self.dip_s = [0.0; NOUT];
        self.body_state = [[0.0; 3]; 2];
        self.warmth_low = [0.0; 2];
        self.warmth_mix = self.warmth as f32;
        self.pickup_state = [[0.0; 3]; 2];
        self.equalizer.reset();
        self.cabinet.reset();
        self.lid.reset();
        self.pickup_gain = self.concert_grand.pickup();
        self.pickup_ramp_left = 0;
        self.idle = true;
    }

    /// Per bank of four keys: (keys sounding, first-order / second-order
    /// dispersion sections computed, samples it runs ahead of the bridge).
    pub fn bank_stats(&self) -> Vec<(usize, usize, usize, usize)> {
        self.banks.iter().map(|b| (b.n_active, b.sections().0, b.sections().1, b.blk)).collect()
    }

    pub fn active_voices(&self) -> usize {
        self.active.len()
    }

    pub fn active_strings(&self) -> usize {
        self.active.iter().map(|&i| self.voices[i].n_strings()).sum()
    }

    /// Render `n` (<= MAX_BLOCK) samples into `out_l` / `out_r`.
    pub fn process(&mut self, n: usize) {
        self.process_block(n, None);
    }

    /// Also accumulate the largest stage peaks since the caller last cleared them.
    pub fn process_monitored(&mut self, n: usize, peaks: &mut SignalPeaks) {
        self.process_block(n, Some(peaks));
    }

    fn process_block(&mut self, n: usize, mut peaks: Option<&mut SignalPeaks>) {
        let n = n.min(MAX_BLOCK);
        let mut off = 0;
        while off < n {
            let len = CHUNK.min(n - off);
            if self.idle {
                self.out_l[off..off + len].fill(0.0);
                self.out_r[off..off + len].fill(0.0);
            } else {
                self.chunk(off, len, peaks.as_deref_mut());
            }
            off += len;
        }
    }

    /// `len` (<= CHUNK) samples into `out_l` / `out_r` from `off`.
    fn chunk(&mut self, off: usize, len: usize, mut peaks: Option<&mut SignalPeaks>) {
        self.dirty |= self.structure.advance_mix(len);
        for _ in 0..WAKE_PER_CHUNK {
            match self.pending.pop() {
                Some(i) => {
                    // strings at rest that are woken to ring along
                    if !self.voices[i].active {
                        self.apply_voicing(i, true);
                        self.activate(i, self.strike_shift);
                    }
                }
                None => break,
            }
        }
        for &idx in &self.active {
            let voice = &mut self.voices[idx];
            if self.conserve_passive_strings || voice.passive_gain < 1.0 {
                self.dirty |= voice.fade_passive(len, self.conserve_passive_strings);
            }
            if voice.update_lever() {
                self.dirty = true;
            }
        }
        if self.dirty {
            self.refresh();
        }
        let symp = self.sympathetic.clamp(0.0, 1.0);
        let long_gain = LONG_COUPLING * self.longitudinal;
        // (next[b]: the sample from which bank `b` has to be computed next)
        let mut next = [usize::MAX; NKEYS / KPB];
        for (b, at) in self.banks.iter_mut().zip(next.iter_mut()) {
            b.long_on = [false; KPB];
            b.a_done = 0;
            b.b_done = 0;
            if b.n_active > 0 {
                *at = 0;
            }
        }
        let mut n_long = 0;
        let quiet = self.quiet_mix as f32;
        let damper = self.pedal as f32;
        for &idx in &self.active {
            let v = &self.voices[idx];
            let b = &mut self.banks[idx / KPB];
            b.sync(idx % KPB, v);
            let lift = if self.sostenuto_keys[idx] { 1.0 } else { damper };
            let tail = if v.released_strike() { 1.05 * quiet * lift } else { 0.0 };
            b.sync_tail(idx % KPB, v, tail, symp as f32);
            if v.longitudinal_on() && long_gain > 0.0 && n_long < MAX_LONG {
                n_long += 1;
                b.long_on[idx % KPB] = true;
            }
        }
        self.acc.clear(len);
        let kmask = self.knock_buf.len() - 1;
        let duplex_amount = self.duplex_amount as f32;

        // strings, hammers, bridge and soundboard
        for t in 0..len {
            for bi in 0..next.len() {
                if next[bi] == t {
                    let b = &mut self.banks[bi];
                    let vs = &mut self.voices[bi * KPB..(bi + 1) * KPB];
                    b.fixup(vs, &self.vz);
                    b.phase_a(t, b.blk.min(len - t), vs, long_gain, duplex_amount, &mut self.acc);
                    next[bi] = b.a_done;
                }
            }
            // bridge velocities and forces
            let s: [f64; NZONES] = std::array::from_fn(|z| self.acc.s[t][z].sum() as f64);
            let mut h = self.board.h;
            self.structure.add_history(&mut h);
            let mut vz = [0.0; NZONES];
            for i in 0..NZONES {
                let mut a = 0.0;
                for j in 0..NZONES {
                    a += self.p_mat[i][j] * symp * h[j] + self.q_mat[i][j] * s[j];
                }
                vz[i] = a;
            }
            let mut f = [0.0f32; NZONES];
            for i in 0..NZONES {
                let mut a = 2.0 * s[i] + self.acc.fl[t][i];
                for j in 0..NZONES {
                    a -= self.k_mat[i][j] * vz[j];
                }
                f[i] = a as f32;
                self.vz[i][t] = vz[i] as f32;
            }
            let mut fk = 0.0;
            if self.knock_left > 0 {
                fk = self.knock_buf[self.knock_pos];
                self.knock_buf[self.knock_pos] = 0.0;
                self.knock_left -= 1;
            }
            self.knock_pos = (self.knock_pos + 1) & kmask;
            let landing = self.acc.damper_landing[t].sum();
            // Limit the common shock when the pedal seats a whole chord.
            let felt_stop = (0.24 * KNOCK_FORCE * self.release_noise) as f32
                * landing / (1.0 + 0.35 * landing);
            let mut o = self.board.step(&f, fk + self.acc.felt[t] + self.acc.stops[t] - felt_stop);
            self.structure.step(&f, &mut o);
            if let Some(peaks) = peaks.as_deref_mut() {
                for (drive, motion) in s.into_iter().zip(vz) {
                    peaks.string_drive = peaks.string_drive.max(drive.abs() as f32);
                    peaks.bridge_motion = peaks.bridge_motion.max(motion.abs() as f32);
                }
                peaks.soundboard_radiation = peaks.soundboard_radiation.max(o[0].abs()).max(o[1].abs());
            }
            for c in 0..NOUT {
                self.rad[c][t] = o[c];
            }
        }
        for (bi, b) in self.banks.iter_mut().enumerate() {
            if b.n_active > 0 {
                b.fixup(&self.voices[bi * KPB..(bi + 1) * KPB], &self.vz);
            }
        }

        // per key: energy, the per-key correction of the partial levels (`morph.rs`)
        let (mut ml, mut mr) = ([0.0f32; CHUNK], [0.0f32; CHUNK]);
        let morph = self.morph as f32;
        for &idx in &self.active {
            let (b, k) = (&mut self.banks[idx / KPB], idx % KPB);
            let v = &mut self.voices[idx];
            v.account(b.take_energy(k) as f64, len, b.xk[len - 1][k] as f64);
            if v.morph_fade > 0.0 {
                let mut x = [0.0f32; CHUNK];
                for t in 0..len {
                    x[t] = b.xk[t][k];
                }
                v.run_morph(&x[..len], morph, &mut ml[..len], &mut mr[..len]);
            }
        }

        // The board is not baffled: at low frequencies the sound from
        // its two faces cancels progressively (first-order high-pass).
        // Far away that happens below ~100 Hz; the close microphones
        // sit in the near field of the upper face, where the path
        // around the rim is much longer than the direct one, and
        // keep the fundamentals of the bass.
        for c in 0..NOUT {
            let (g, mut st) = (self.dip_c[c], self.dip_s[c]);
            for o in self.rad[c][..len].iter_mut() {
                st += g * (*o - st);
                *o -= st;
            }
            self.dip_s[c] = st;
        }
        // The room: fed with the board's distant radiation and the strings' tone.
        let (rm, rs) = (self.room_modal as f32, self.room_tone as f32);
        let mut feed = [[0.0f32; CHUNK]; NF];
        for d in 0..NF {
            let sign = if d % 2 == 0 { rs } else { -rs };
            for t in 0..len {
                feed[d][t] = rm * self.rad[2 + d][t] + sign * self.acc.out[t][2].sum();
            }
        }
        let (mut wl, mut wr) = ([0.0f32; CHUNK], [0.0f32; CHUNK]);
        let audience = self.audience_mix as f32;
        self.room.process(&feed, len, audience, &mut wl, &mut wr);
        // The tone of the strings as radiated next to the bridge fills in
        // where the soundboard's modes happen to cancel at the microphones
        // (`voicing.rs`).
        let body = self.body as f32;
        let direct = self.direct as f32 * (1.0 - 0.12 * body);
        let (bo, room_amount, gain) = (self.board_out as f32, self.room_amount as f32, self.gain as f32);
        let [bass, mid, bright] = self.body_coefficients;
        let brightness = (0.42 * self.brightness) as f32;
        // Convert the modal pickup weights to the close-mic mix level.
        let cabinet_amount = 6.0 * self.cabinet_amount as f32;
        let cabinet_gains = self.cabinet_bands.map(|gain| gain as f32 * cabinet_amount);
        // The early case paths add coherently to the board's direct sound.
        // Bring them in gently as the shared cabinet control is raised.
        let case_amount = self.cabinet_amount as f32;
        let case_gains = self.cabinet_bands.map(|gain| gain as f32 * case_amount / (0.45 + 0.55 * case_amount));
        if cabinet_amount == 0.0 {
            self.cabinet.reset();
        }
        let lid_amount = self.lid_amount as f32;
        // Complementary bands keep the concert radiation separate from the player EQ.
        let pickup_target = self.concert_grand.pickup();
        let ramp_step: [f32; 4] = if self.pickup_ramp_left > 0 {
            std::array::from_fn(|i| (pickup_target[i] - self.pickup_gain[i]) / self.pickup_ramp_left as f32)
        } else {
            [0.0; 4]
        };
        let release_noise = self.release_noise as f32;
        let mech_mask = self.mech_l.len() - 1;
        let warmth_target = self.warmth as f32;
        for t in 0..len {
            self.warmth_mix += self.warmth_slew * (warmth_target - self.warmth_mix);
            let body_gain = 0.55 * body + 0.27 * self.warmth_mix + 0.95 * quiet;
            let mut board = [self.rad[0][t], self.rad[1][t]];
            for (signal, [low, broad, _]) in board.iter_mut().zip(&mut self.body_state) {
                *low += bass * (*signal - *low);
                *broad += mid * (*signal - *broad);
                *signal += body_gain * (*broad - *low);
            }
            let bridge = [direct * self.acc.out[t][0].sum(), direct * self.acc.out[t][1].sum()];
            // Soften the close pickup's upper partials before adding the
            // mechanical sounds and duplex strings. The rim uses the raw drive.
            let mut near_strings = bridge;
            for (signal, low) in near_strings.iter_mut().zip(&mut self.warmth_low) {
                *low += self.warmth_low_pass * (*signal - *low);
                *signal -= (0.30 * self.warmth_mix) * (*signal - *low);
            }
            let mut mech = [0.0f32; 2];
            if self.mech_left > 0 {
                mech[0] = self.mech_l[self.mech_pos];
                mech[1] = self.mech_r[self.mech_pos];
                self.mech_l[self.mech_pos] = 0.0;
                self.mech_r[self.mech_pos] = 0.0;
                self.mech_left -= 1;
            }
            self.mech_pos = (self.mech_pos + 1) & mech_mask;
            let friction = self.damper_friction.step(self.acc.damper_rub[t].map(|drive| drive.sum()), release_noise);
            mech[0] += friction[0];
            mech[1] += friction[1];
            let l = bo * board[0] + near_strings[0] + ml[t] + mech[0];
            let r = bo * board[1] + near_strings[1] + mr[t] + mech[1];
            let [mut l, mut r] = [l + self.acc.duplex[t][0].sum(), r + self.acc.duplex[t][1].sum()];
            let radiation = [bo * self.rad[0][t], bo * self.rad[1][t]];
            if cabinet_amount > 0.0 {
                let [rim_l, rim_r] = self.cabinet.step(radiation, bridge, cabinet_gains);
                l += rim_l;
                r += rim_r;
            }
            let [ear_l, ear_r] = self.lid.step([l, r], radiation, case_gains, self.lid_opening as f32, lid_amount, audience);
            l = ear_l + room_amount * wl[t];
            r = ear_r + room_amount * wr[t];
            for (signal, [_, _, low]) in [&mut l, &mut r].into_iter().zip(&mut self.body_state) {
                *low += bright * (*signal - *low);
                *signal += brightness * (*signal - *low);
            }
            if self.pickup_ramp_left > 0 {
                self.pickup_ramp_left -= 1;
                self.pickup_gain = if self.pickup_ramp_left == 0 {
                    pickup_target
                } else {
                    std::array::from_fn(|i| self.pickup_gain[i] + ramp_step[i])
                };
            }
            let [bass_gain, low_mid_gain, presence_gain, treble_gain] = self.pickup_gain;
            for (sample, state) in [&mut l, &mut r].into_iter().zip(&mut self.pickup_state) {
                for (low, coefficient) in state.iter_mut().zip(self.pickup_coeff) {
                    *low += coefficient * (*sample - *low);
                }
                // At unity the lowpass terms cancel and the signal passes through.
                *sample = *sample * treble_gain
                    + (bass_gain - low_mid_gain) * state[0]
                    + (low_mid_gain - presence_gain) * state[1]
                    + (presence_gain - treble_gain) * state[2];
            }
            [l, r] = self.equalizer.process(l, r);
            // Adjust only the stereo difference before output limiting.
            let spread = 0.5 * (self.stereo_width as f32 - 1.0) * (l - r);
            if self.stereo_width == 0.0 {
                l = 0.5 * (l + r);
                r = l;
            } else {
                l += spread;
                r -= spread;
            }
            self.out_l[off + t] = soft_clip(l * gain);
            self.out_r[off + t] = soft_clip(r * gain);
        }

        // Retire silent strings, or update them if a pedal keeps them open.
        let selected_setup = self.selected_setup();
        let mut i = 0;
        while i < self.active.len() {
            let idx = self.active[i];
            let v = &mut self.voices[idx];
            let b = &mut self.banks[idx / KPB];
            let slot = idx % KPB;
            let faded = v.passive_gain == 0.0;
            if faded || (!v.held && v.is_silent() && !b.release_ringing(slot)
                && (duplex_amount == 0.0 || !b.duplex_ringing(slot))) {
                if faded || (!v.keep_alive && !self.sostenuto_keys[idx]) {
                    v.keep_alive = false;
                    v.reset();
                    b.clear_key(slot);
                    b.set_active(slot, false);
                    self.active.swap_remove(i);
                    self.dirty = true;
                    continue;
                }
                let pitch = self.pitch_ratios[idx];
                if self.installed_voicing[idx] != selected_setup {
                    self.apply_voicing(idx, true);
                    self.activate(idx, self.strike_shift);
                } else if !b.pitch_matches(slot, pitch) {
                    b.tune_strings(slot, v, pitch, self.string_detune, self.strike_shift);
                }
            }
            i += 1;
        }
        if self.active.is_empty() && self.pending.is_empty() && self.knock_left == 0 && self.mech_left == 0 && self.board.quiet && self.structure.is_quiet() && self.room.quiet && self.cabinet.is_quiet() && self.lid.is_quiet() {
            self.board.reset();
            self.structure.reset();
            self.room.reset();
            self.dip_s = [0.0; NOUT];
            self.body_state = [[0.0; 3]; 2];
            self.warmth_low = [0.0; 2];
            self.warmth_mix = warmth_target;
            self.pickup_state = [[0.0; 3]; 2];
            self.equalizer.reset();
            self.cabinet.reset();
            self.lid.reset();
            self.pickup_gain = self.concert_grand.pickup();
            self.pickup_ramp_left = 0;
            self.idle = true;
        }
    }
}

#[cfg(test)]
mod action_tests {
    use super::*;
    use std::f64::consts::{PI, TAU};

    #[test]
    fn playback_pressure_retires_only_unplayed_strings() {
        let mut piano = Engine::with_unison(48_000.0, Unison::Acoustic);
        piano.set_pedal(true);
        piano.note_on(60, 0.7);
        piano.process(2048);
        piano.note_off(60);
        assert_eq!(piano.active_voices(), NKEYS);
        piano.conserve_passive_strings = true;
        piano.process(256);
        assert!((0.1..0.99).contains(&piano.voices[0].passive_gain));
        piano.note_on(64, 0.7);
        piano.process(2048);
        assert_eq!(piano.active_voices(), 2);
        assert_eq!(piano.voices[60 - MIDI_LO].passive_gain, 1.0);
        assert_eq!(piano.voices[64 - MIDI_LO].passive_gain, 1.0);
        piano.conserve_passive_strings = false;
        piano.set_pedal(false);
        piano.set_pedal(true);
        piano.process(2048);
        assert_eq!(piano.active_voices(), NKEYS);
    }

    #[test]
    fn bridge_attack_pickup_is_transient() {
        for fs in [44_100.0, 48_000.0, 96_000.0] {
            let fundamental_power = |onset: bool| {
                let mut piano = Engine::with_unison(fs, Unison::Acoustic);
                let note = 91;
                let voice = note - MIDI_LO;
                if !onset {
                    piano.voices[voice].key.attack_pickup = 0.0;
                }
                piano.set_hardness(0.45);
                piano.room_amount = 0.0;
                piano.knock = 0.0;
                piano.note_on(note, 0.60);
                let frequency = piano.voices[voice].key.f1 * piano.pitch_ratios[voice];
                let windows = [(0.010, 0.040), (0.145, 0.205)];
                let mut projections = [[0.0f64; 2]; 2];
                for block in 0..(0.210 * fs) as usize / CHUNK + 1 {
                    piano.process(CHUNK);
                    for (i, &sample) in piano.out_l[..CHUNK].iter().enumerate() {
                        let time = (block * CHUNK + i) as f64 / fs;
                        for ((start, end), projection) in windows.into_iter().zip(&mut projections) {
                            if (start..end).contains(&time) {
                                let phase = TAU * frequency * time;
                                let window = (PI * (time - start) / (end - start)).sin().powi(2);
                                projection[0] += f64::from(sample) * window * phase.cos();
                                projection[1] += f64::from(sample) * window * phase.sin();
                            }
                        }
                    }
                }
                projections.map(|[real, imag]| real * real + imag * imag)
            };
            let before = fundamental_power(false);
            let after = fundamental_power(true);
            assert!(after[0] > 1.2 * before[0], "prompt tone at {fs} Hz");
            assert!((after[1] - before[1]).abs() < 1.0e-4 * before[1], "held tone at {fs} Hz");
        }
    }

    #[test]
    fn quiet_tail_pickup_follows_released_strings_and_pedal_lift() {
        for (damper, sostenuto) in [(0.0, false), (0.58, false), (0.0, true)] {
            let energy = |quiet| {
                let mut engine = Engine::with_unison(48_000.0, Unison::Acoustic);
                // Isolate close string radiation from the soundboard and room.
                engine.board_out = 0.0;
                engine.room_amount = 0.0;
                engine.morph = 0.0;
                engine.quiet_mix = quiet;
                engine.note_on(60, 0.65);
                engine.set_pedal_position(damper);
                if sostenuto { engine.set_sostenuto(true, true); }
                engine.process(4_096);
                let held = engine.out_l[..4_096].iter().map(|sample| sample * sample).sum::<f32>();
                engine.note_off(60);
                engine.process(4_096);
                let tail = engine.out_l[2_048..4_096].iter().map(|sample| sample * sample).sum::<f32>();
                (held, tail)
            };
            let (normal_held, normal_tail) = energy(0.0);
            let (quiet_held, quiet_tail) = energy(0.65);
            assert_eq!(quiet_held, normal_held);
            if damper > 0.0 || sostenuto {
                assert!(quiet_tail > 1.3 * normal_tail);
            } else {
                assert_eq!(quiet_tail, normal_tail);
            }
        }
    }

    #[test]
    fn strike_shift_changes_the_next_attack_and_keeps_the_held_note() {
        let mut unshifted = Engine::with_unison(48_000.0, Unison::Acoustic);
        let mut shifted = Engine::with_unison(48_000.0, Unison::Acoustic);
        for piano in [&mut unshifted, &mut shifted] {
            piano.room_amount = 0.0;
            piano.note_on(60, 0.6);
            piano.process(4_096);
        }

        shifted.set_strike_shift(0.04);
        unshifted.process(4_096);
        shifted.process(4_096);
        assert_eq!(&unshifted.out_l[..4_096], &shifted.out_l[..4_096]);

        for piano in [&mut unshifted, &mut shifted] {
            piano.note_off(60);
            piano.process(1_024);
            piano.note_on(60, 0.6);
            piano.process(4_096);
        }
        let reference = &unshifted.out_l[..4_096];
        let changed = &shifted.out_l[..4_096];
        let difference: f32 = reference.iter().zip(changed).map(|(a, b)| (a - b).powi(2)).sum();
        let energy: f32 = reference.iter().map(|sample| sample.powi(2)).sum();
        assert!(difference > 0.01 * energy);
    }

    #[test]
    fn retuning_waits_for_the_next_strike_and_keeps_voicing_and_instances_independent() {
        let mut first = Engine::with_unison(48_000.0, Unison::Acoustic);
        first.prepare_voicings();
        first.select_voicing(2, 0);
        let idx = 69 - MIDI_LO;
        let (bank, slot) = (idx / KPB, idx % KPB);
        first.note_on(69, 0.6);
        first.process(4_096);
        first.set_tuning(442.0, 0.0, Temperament::JustC);
        first.process(4_096);
        assert!(first.banks[bank].pitch_matches(slot, 1.0));
        assert!(first.voices[idx].held);

        let mut second = Engine::with_unison(48_000.0, Unison::Acoustic);
        second.note_on(69, 0.6);
        assert!(second.banks[bank].pitch_matches(slot, 1.0));

        first.note_off(69);
        first.process(1_024);
        first.note_on(69, 0.6);
        assert!(first.banks[bank].pitch_matches(slot, 442.0 / A4_DEFAULT));
        assert_eq!(first.installed_voicing[idx], 6);
        assert!(first.voices[idx].held);
    }

    #[test]
    fn repeated_strokes_follow_the_moving_strings_through_let_off() {
        for fs in [44_100.0, 48_000.0, 96_000.0] {
            let mut piano = Engine::with_unison(fs, Unison::Acoustic);
            for (note, shift, trim) in [(33, 0.0, -6.0), (60, 0.033, 3.0), (94, -0.027, 0.0)] {
                piano.all_off();
                piano.set_pedal(true);
                piano.set_strike_shift(shift);
                piano.set_string_detune(0.85);
                piano.set_key_level(note, trim);
                piano.note_on(note, 0.82);
                for _ in 0..12 { piano.process(653); }
                piano.note_off(note);
                piano.process((0.009 * fs) as usize);
                let idx = note - MIDI_LO;
                let position = |p: &Engine| p.banks[idx / KPB].strike_displacement(idx % KPB);
                let before = position(&piano);
                assert!(before[0].abs() > 1e-10);
                piano.note_on(note, 0.35);
                assert_eq!(position(&piano), before);
                // Compare the line integral against the contact solver's
                // sample-by-sample velocity integral up to first compression.
                for _ in 0..(0.025 * fs) as usize {
                    let v = &piano.voices[idx];
                    for (&y, actual) in v.contact_positions().iter().zip(position(&piano)) {
                        assert!((y * v.excitation_gain - actual).abs() < 1e-8, "{note} at {fs} Hz");
                    }
                    if v.hammer.contact_samples > 0 { break; }
                    piano.process(1);
                }
                assert!(piano.voices[idx].hammer.contact_samples > 0);
                piano.all_off();
                assert!(position(&piano).iter().all(|&y| y == 0.0));
            }
        }
    }

    #[test]
    fn weak_strikes_and_fast_repetitions_reach_the_strings() {
        for sample_rate in [44_100.0, 48_000.0, 96_000.0] {
            let mut piano = Engine::with_unison(sample_rate, Unison::Acoustic);
            piano.knock = 0.0;
            piano.set_hardness(0.45);
            let voice = 60 - MIDI_LO;
            let [weak, strong] = [1.0 / 127.0, 0.8].map(|velocity| {
                piano.all_off();
                piano.note_on(60, velocity);
                (1..=40).find(|_| {
                    piano.process((sample_rate / 1000.0).round() as usize);
                    piano.voices[voice].hammer.contact_samples > 0
                }).expect("hammer reaches the strings")
            });
            assert!(weak > strong);
            piano.all_off();
            piano.note_on(60, 0.38);
            for _ in 0..6 {
                for _ in 0..3 {
                    piano.process((0.020 * sample_rate) as usize);
                }
                assert!(piano.voices[voice].hammer.contact_samples > 0);
                piano.note_off_with_velocity(60, 0.85);
                piano.process((0.011 * sample_rate) as usize);
                piano.note_on(60, 0.38);
                assert_eq!(piano.voices[voice].hammer.contact_samples, 0);
            }
        }
    }

    #[test]
    fn soft_treble_notes_keep_a_consistent_level_across_felt_variations() {
        // Long contact relative to the period used to let the random felt
        // texture change the output by over 6 dB on these two keys.
        for (fs, note) in [(44_100.0, 94), (48_000.0, 99)] {
            let mut piano = Engine::with_unison(fs, Unison::Acoustic);
            piano.set_hardness(0.45);
            piano.set_warmth(0.35);
            piano.knock = 0.8;
            piano.room_amount = 0.0;
            let mut quietest = f64::INFINITY;
            let mut loudest = 0.0_f64;
            for _ in 0..14 {
                piano.all_off();
                piano.note_on(note, 0.145);
                let mut energy = 0.0;
                for _ in 0..9 {
                    piano.process(960);
                    for channel in [&piano.out_l, &piano.out_r] {
                        energy += channel[..960].iter().map(|s| f64::from(*s).powi(2)).sum::<f64>();
                    }
                }
                quietest = quietest.min(energy);
                loudest = loudest.max(energy);
            }
            let range_db = 10.0 * (loudest / quietest).log10();
            assert!(range_db < 3.0, "note {note} at {fs} Hz varied by {range_db} dB");
        }
    }

    #[test]
    fn hammer_texture_follows_contact_and_keybed_arrives_later() {
        let mut engine = Engine::with_unison(48_000.0, Unison::Acoustic);
        for level in [0.0, 0.8] {
            engine.all_off();
            engine.knock = level;
            engine.note_on(60, 0.7);
            let mut first_contact = None;
            let mut first_stop = None;
            for block in 0..160 {
                engine.process(CHUNK);
                if let Some(i) = engine.acc.felt.iter().position(|sample| *sample != 0.0) {
                    first_contact.get_or_insert(block * CHUNK + i);
                }
                if let Some(i) = engine.acc.stops.iter().position(|sample| *sample != 0.0) {
                    first_stop.get_or_insert(block * CHUNK + i);
                }
            }
            assert_eq!(first_contact.is_some(), level > 0.0);
            assert_eq!(first_stop.is_some(), level > 0.0);
            if let (Some(contact), Some(bottom)) = (first_contact, first_stop) {
                assert!(contact < bottom);
            }
            assert!(!engine.voices[60 - MIDI_LO].hammer_moving());
            assert!(engine.acc.felt.iter().all(|&sample| sample == 0.0));
        }
    }

    #[test]
    fn attack_grain_is_driven_by_strong_contacts_and_clears_after_the_stroke() {
        for (grain, velocity, audible) in [(0.0, 0.9, false), (1.0, 0.22, false), (1.0, 0.9, true)] {
            let mut engine = Engine::with_unison(48_000.0, Unison::Acoustic);
            engine.knock = 0.0;
            engine.set_attack_grain(grain);
            engine.note_on(60, velocity);
            let mut energy = 0.0;
            for _ in 0..60 {
                engine.process(CHUNK);
                energy += engine.acc.felt.iter().map(|value| value.powi(2)).sum::<f32>();
                assert!(engine.acc.stops.iter().all(|sample| *sample == 0.0));
            }
            assert_eq!(energy > 0.0, audible);
            engine.process(2_048);
            assert!(engine.acc.felt.iter().all(|sample| *sample == 0.0));
            engine.all_off();
            engine.process(CHUNK);
            assert!(engine.out_l[..CHUNK].iter().all(|sample| *sample == 0.0));
        }
    }

    #[test]
    fn concert_scales_replace_the_struck_strings_without_rebuilding_held_notes() {
        let mut piano = Engine::with_unison(48_000.0, Unison::Acoustic);
        piano.prepare_voicings();
        piano.set_tuning(442.0, 0.0, Temperament::Equal);
        let note = 34;
        let idx = note - MIDI_LO;
        let bank = idx / KPB;
        let slot = idx % KPB;
        piano.note_on(note, 0.65);
        piano.process(4_096);
        assert_eq!(piano.voices[idx].key.n_struck, 2);

        for (grand, strings, stiffness, unison) in [
            (ConcertGrand::Cfx, 3, 2, 0),
            (ConcertGrand::ModelD, 3, 0, 2),
            (ConcertGrand::D282, 2, 1, 1),
            (ConcertGrand::F1, 2, 1, 1),
        ] {
            let old_length = piano.voices[idx].key.length;
            piano.set_concert_grand(grand);
            piano.select_voicing(stiffness, unison);
            piano.process(2_048);
            assert_eq!(piano.voices[idx].key.length, old_length);

            piano.note_off(note);
            piano.process(2_048);
            piano.note_on(note, 0.65);
            piano.process(4_096);
            let key = &piano.voices[idx].key;
            let base = Unison::Acoustic.key_params_for(note, grand);
            assert_eq!(key.n_struck, strings);
            assert_eq!(key.length, base.length);
            assert_eq!(key.b_inh, base.b_inh * [0.72, 1.0, 1.35][stiffness]);
            assert!(piano.banks[bank].pitch_matches(slot, piano.pitch_ratios[idx]));
            assert!(piano.out_l.iter().all(|sample| sample.is_finite()));
            assert!(piano.out_l.iter().any(|sample| sample.abs() > 0.001));
        }
    }

    #[test]
    fn switching_a_held_chord_ramps_the_pickup_without_resetting_the_player_eq() {
        let mut piano = Engine::with_unison(48_000.0, Unison::Acoustic);
        piano.set_eq_band(0, 120.0, 1.3, 0.8);
        let eq = piano.equalizer.target(0);
        piano.set_concert_grand(ConcertGrand::Cfx);
        let start = ConcertGrand::Cfx.pickup();
        assert_eq!(piano.pickup_gain, start);
        piano.note_on(60, 0.62);
        piano.process(128);
        piano.set_concert_grand(ConcertGrand::ModelD);
        let end = ConcertGrand::ModelD.pickup();
        piano.process(600);
        for i in 0..start.len() {
            assert!((piano.pickup_gain[i] - 0.5 * (start[i] + end[i])).abs() < 1e-4);
        }
        let midway = piano.pickup_gain;
        piano.set_concert_grand(ConcertGrand::D282);
        assert_eq!(piano.pickup_gain, midway);
        piano.process(1200);
        assert_eq!(piano.pickup_gain, ConcertGrand::D282.pickup());
        assert!(piano.voices[60 - MIDI_LO].held);
        assert_eq!(piano.equalizer.target(0), eq);
    }

    #[test]
    fn stage_peaks_accumulate_without_changing_the_audio() {
        let mut monitored = Engine::with_unison(48_000.0, Unison::Acoustic);
        let mut normal = Engine::with_unison(48_000.0, Unison::Acoustic);
        let mut peaks = SignalPeaks::default();
        monitored.process_monitored(513, &mut peaks);
        assert_eq!([peaks.string_drive, peaks.bridge_motion, peaks.soundboard_radiation], [0.0; 3]);
        for engine in [&mut monitored, &mut normal] {
            engine.note_on(48, 0.68);
            engine.note_on(67, 0.72);
        }
        monitored.process_monitored(513, &mut peaks);
        normal.process(513);
        assert_eq!(monitored.out_l[..513], normal.out_l[..513]);
        assert_eq!(monitored.out_r[..513], normal.out_r[..513]);
        let measured = [peaks.string_drive, peaks.bridge_motion, peaks.soundboard_radiation];
        assert!(measured.iter().all(|&peak| peak.is_finite() && peak > 0.0), "{measured:?}");

        monitored.all_off();
        monitored.process_monitored(513, &mut peaks);
        assert_eq!(measured, [peaks.string_drive, peaks.bridge_motion, peaks.soundboard_radiation]);
    }

    #[test]
    fn calibrated_dampers_and_sostenuto_follow_only_captured_keys() {
        let mut piano = Engine::with_unison(48_000.0, Unison::Acoustic);
        piano.set_pedal_range(0.16, 0.63);
        piano.set_pedal_position(0.12);
        assert_eq!(piano.pedal, 0.0);
        piano.note_on(48, 0.6);
        piano.set_sostenuto(true, true);
        piano.note_off(48);
        piano.note_on(60, 0.6);
        piano.set_sostenuto(true, true);
        piano.note_off(60);
        piano.set_pedal_position(0.4);
        assert!((piano.pedal - (0.4 - 0.16) / 0.47).abs() < 1e-10);
        assert_eq!(piano.voices[48 - MIDI_LO].damp_target, 1.0);
        assert!(piano.voices[60 - MIDI_LO].damp_target < 1.0);
        piano.set_pedal_position(0.7);
        piano.set_sostenuto(false, true);
        assert_eq!(piano.voices[48 - MIDI_LO].damp_target, 1.0);
        piano.set_pedal_position(0.0);
        assert!(piano.voices[48 - MIDI_LO].damp_target < 1.0);
        piano.note_on(60, 0.6);
        piano.set_sostenuto(true, false);
        piano.note_off(60);
        assert!(piano.voices[60 - MIDI_LO].damp_target < 1.0);
        piano.all_off();
        assert!(!piano.sostenuto_down && !piano.sostenuto_keys.contains(&true));
    }

    #[test]
    fn key_trim_changes_rendered_level_independently_of_touch_and_neighbours() {
        let render = |db: f64, note: usize| {
            let mut piano = Engine::with_unison(44_100.0, Unison::Acoustic);
            piano.set_key_level(60, db);
            piano.note_on(note, 0.55);
            let mut energy = 0.0;
            for _ in 0..48 {
                piano.process(128);
                for &sample in &piano.out_l[..128] { energy += f64::from(sample).powi(2); }
            }
            (piano.last_hammer_velocity, energy)
        };
        let (velocity, quiet) = render(-6.0, 60);
        let (louder_velocity, loud) = render(6.0, 60);
        assert_eq!(velocity, louder_velocity);
        assert!((10.0 * (loud / quiet).log10() - 12.0).abs() < 1.0);
        assert_eq!(render(-6.0, 61), render(6.0, 61));
    }

    #[test]
    fn stereo_and_touch_controls_reach_the_audio_output() {
        let mut piano = Engine::with_unison(48_000.0, Unison::Acoustic);
        piano.touch_exponent = 2.0;
        piano.note_on(72, 0.5);
        let light = piano.last_hammer_velocity;
        piano.touch_exponent = 0.5;
        piano.note_on(72, 0.5);
        assert!(piano.last_hammer_velocity > light);
        piano.stereo_width = 0.0;
        piano.audience_mix = 1.0;
        piano.set_eq_band(1, 900.0, 3.0, 0.8);
        for _ in 0..10 {
            piano.process(128);
            assert_eq!(&piano.out_l[..128], &piano.out_r[..128]);
        }
        assert!(piano.out_l[..128].iter().any(|x| x.abs() > 1e-5));
    }

    #[test]
    fn hard_strike_tension_is_bounded_and_returns_to_nominal() {
        let mut engine = Engine::with_unison(48_000.0, Unison::Acoustic);
        engine.note_on(60, 1.0);
        let mut peak = 0.0_f32;
        for _ in 0..48 {
            engine.process(128);
            peak = peak.max(engine.voices[60 - MIDI_LO].tension_delay_reduction());
        }
        assert!(peak > 0.0 && peak <= 0.25);
        assert_eq!(engine.voices[60 - MIDI_LO].tension_delay_reduction(), 0.0);
        assert!(engine.out_l[..128].iter().all(|sample| sample.is_finite()));
    }

    #[test]
    fn pedal_noise_uses_hysteresis_and_clears_on_reset() {
        let mut engine = Engine::with_unison(48_000.0, Unison::Acoustic);
        engine.pedal_noise = 1.0;
        engine.set_pedal_position(0.13);
        assert!(engine.knock_left > 0);
        let before = engine.noise_seed;
        engine.set_pedal_position(0.11);
        engine.set_pedal_position(0.13);
        assert_eq!(before, engine.noise_seed);
        engine.set_pedal_position(0.02);
        assert_ne!(before, engine.noise_seed);
        engine.set_soft_pedal_motion(true);
        engine.all_off();
        assert_eq!(engine.knock_left, 0);
        assert!(engine.knock_buf.iter().all(|&sample| sample == 0.0));
    }

    #[test]
    fn release_modes_wait_for_felt_contact_and_stop_on_reset() {
        for fs in [44_100.0, 48_000.0, 96_000.0] {
            let mut piano = Engine::with_unison(fs, Unison::Acoustic);
            piano.pedal_resonance = false;
            let ringing = |piano: &Engine, note: usize| {
                let idx = note - MIDI_LO;
                piano.banks[idx / KPB].release_ringing(idx % KPB)
            };
            let notes = [36, 60, 72, 90];
            piano.set_pedal(true);
            for note in notes {
                piano.note_on(note, 0.72);
            }
            piano.set_sostenuto(true, true);
            piano.process(4_096);
            for note in notes {
                piano.note_off(note);
            }
            piano.process(2_048);
            assert!(notes.iter().all(|&note| !ringing(&piano, note)));
            piano.set_pedal(false);
            piano.process(2_048);
            assert!(notes.iter().all(|&note| !ringing(&piano, note)));
            piano.set_sostenuto(false, false);
            piano.process(4_096);
            for note in notes {
                assert_eq!(ringing(&piano, note), note < 90, "{note} at {fs} Hz");
            }
            piano.note_on(60, 0.65);
            piano.process(CHUNK);
            assert!(ringing(&piano, 60));
            piano.all_off();
            piano.process(512);
            assert!(notes.iter().all(|&note| !ringing(&piano, note)));
            assert!(piano.out_l[..512].iter().all(|&sample| sample == 0.0));
        }
    }

    #[test]
    fn pedal_return_rubs_only_released_damped_strings() {
        let mut piano = Engine::with_unison(48_000.0, Unison::Acoustic);
        piano.pedal_resonance = false;
        piano.sympathetic = 0.0;
        piano.knock = 0.0;
        let drive = |piano: &mut Engine| {
            piano.acc.clear(CHUNK);
            let mut peak = 0.0_f32;
            let mut landing = 0.0_f32;
            for _ in 0..40 {
                piano.process(CHUNK);
                for [left, right] in &piano.acc.damper_rub {
                    peak = peak.max(left.sum() + right.sum());
                }
                for force in &piano.acc.damper_landing {
                    landing = landing.max(force.sum());
                }
            }
            (peak, landing)
        };
        let mut close = |note, held: bool, latched: bool, position| {
            piano.all_off();
            piano.set_pedal(true);
            piano.note_on(note, 0.64);
            if latched {
                piano.set_sostenuto(true, true);
            }
            piano.process(3_200);
            if !held {
                piano.note_off(note);
                piano.process(1_600);
            }
            piano.set_pedal_position(position);
            let on_return = drive(&mut piano);
            if latched {
                piano.set_sostenuto(false, true);
            } else {
                piano.set_pedal(true);
            }
            (on_return, drive(&mut piano))
        };

        let ((pedal_up, landing), reopening) = close(60, false, false, 0.0);
        assert!(pedal_up > 1e-6 && landing > 0.0);
        assert_eq!(reopening, (0.0, 0.0));
        let ((partial_return, partial_landing), _) = close(60, false, false, 0.4);
        assert!(partial_return > 1e-6 && partial_return < pedal_up);
        assert!(partial_landing > 0.0 && partial_landing < landing);
        assert_eq!(close(60, true, false, 0.0).0, (0.0, 0.0));
        assert_eq!(close(94, false, false, 0.0).0, (0.0, 0.0));
        let (still_latched, (sostenuto_up, seat)) = close(60, false, true, 0.0);
        assert_eq!(still_latched, (0.0, 0.0));
        assert!(sostenuto_up > 1e-6 && seat > 0.0);

        piano.all_off();
        piano.set_pedal(true);
        piano.set_pedal(false);
        assert_eq!(drive(&mut piano), (0.0, 0.0));
    }

    #[test]
    fn rail_settling_depends_on_felt_shape_instead_of_key_return_speed() {
        let mut piano = Engine::with_unison(48_000.0, Unison::Acoustic);
        let mut release = |note, velocity| {
            piano.all_off();
            piano.set_pedal(true);
            piano.note_on(note, 0.6);
            piano.note_off_with_velocity(note, velocity);
            piano.set_pedal(false);
            piano.voices[note - MIDI_LO].damper_close_coefficient
        };
        assert_eq!(release(36, 0.0), release(36, 1.0));
        assert!(release(36, 0.5) < release(60, 0.5));
        assert!(release(60, 0.5) < release(72, 0.5));
    }

    #[test]
    fn fast_release_seats_felt_faster_and_drives_a_louder_key_return() {
        let mut engine = Engine::with_unison(48_000.0, Unison::Acoustic);
        engine.knock = 0.0;
        let mut release = |velocity| {
            engine.all_off();
            engine.note_on(60, 0.5);
            engine.process(3200);
            engine.note_off_with_velocity(60, velocity);
            let mut peak = 0.0_f32;
            let mut landing = None;
            let mut stop = None;
            for frame in 0..1500 {
                engine.process(1);
                if engine.acc.damper_landing[0].sum() > 0.0 {
                    landing.get_or_insert(frame);
                }
                if engine.acc.stops[0] < 0.0 {
                    stop.get_or_insert(frame);
                    peak = peak.max(-engine.acc.stops[0]);
                }
            }
            (landing.unwrap(), stop.unwrap(), peak)
        };
        let (slow, late, quiet) = release(0.0);
        let (fast, early, loud) = release(1.0);
        assert!(0 < fast && fast < slow && slow < early && early < late);
        assert!(loud > quiet * 3.9);
    }

    #[test]
    fn half_pedal_leaves_a_tonal_tail_after_key_release() {
        let mut piano = Engine::with_unison(48_000.0, Unison::Acoustic);
        piano.room_amount = 0.0;
        piano.knock = 0.0;
        piano.release_noise = 0.0;
        piano.pedal_noise = 0.0;
        for note in [24, 55, 84] {
            let [closed, partial, open] = [0.0, 0.5, 1.0].map(|pedal| {
                piano.all_off();
                piano.set_pedal_position(pedal);
                piano.note_on(note, 0.6);
                for _ in 0..8 {
                    piano.process(4_096);
                }
                piano.note_off(note);
                for _ in 0..5 {
                    piano.process(4_096);
                }
                piano.process(4_096);
                piano.out_l[..4_096].iter().map(|sample| sample * sample).sum::<f32>()
            });
            assert!(closed < partial && partial < open, "note {note}: {closed}, {partial}, {open}");
        }
    }

    #[test]
    fn half_pedal_response_and_release_follow_damper_contact() {
        let mut engine = Engine::with_unison(44_100.0, Unison::Acoustic);
        engine.knock = 0.0;
        engine.set_pedal_position(0.5);
        assert_eq!(engine.pedal, 0.5);
        engine.set_half_pedal_response(0.0);
        assert_eq!(engine.pedal, 0.25);
        engine.set_half_pedal_response(1.0);
        assert!((engine.pedal - 0.5_f64.sqrt()).abs() < 1e-12);

        engine.set_pedal_position(1.0);
        assert_eq!(engine.pedal, 1.0);
        engine.set_half_pedal_response(0.5);
        let mut release = |note, pedal, noise, repeat| {
            engine.all_off();
            engine.release_noise = noise;
            engine.set_pedal_position(pedal);
            engine.note_on(note, 0.5);
            engine.process(3200);
            engine.note_off(note);
            let mut stop = 0.0_f32;
            let mut landing = 0.0_f32;
            for block in 0..48 {
                if repeat && block == 6 {
                    engine.note_on(note, 0.4);
                }
                engine.process(CHUNK);
                for t in 0..CHUNK {
                    landing = landing.max(engine.acc.damper_landing[t].sum());
                    stop = stop.max(-engine.acc.stops[t]);
                }
            }
            (stop, landing)
        };
        let (stop, landing) = release(60, 0.0, 1.0, false);
        let partial = release(60, 0.5, 1.0, false).1;
        assert!(stop > 0.0 && landing > partial && partial > 0.0);
        assert_eq!(release(60, 1.0, 1.0, false), (stop, 0.0));
        assert_eq!(release(108, 0.0, 1.0, false), (stop, 0.0));
        assert_eq!(release(60, 1.0, 0.0, false), (0.0, 0.0));
        assert_eq!(release(60, 1.0, 1.0, true), (0.0, 0.0));
    }
}
