//! Register-dependent felt contact on the bridge-side waveguide.

use crate::bank::KPB;
use crate::design::{interp, partial_freq, KeyParams, MAX_STRINGS};
use crate::resonators::{mode, Mode};
use crate::simd::F4;
use std::f64::consts::TAU;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shape {
    Wedge,
    Hybrid,
    Flat,
}

impl Shape {
    pub(crate) fn for_note(midi: usize) -> Self {
        // Nominal concert-grand layout. The changeovers vary by instrument.
        match midi {
            ..=55 => Self::Wedge,
            56..=63 => Self::Hybrid,
            _ => Self::Flat,
        }
    }

    pub(crate) fn cutoff_scale(self) -> f64 {
        match self {
            Self::Wedge => 0.82,
            Self::Hybrid => 0.94,
            Self::Flat => 1.08,
        }
    }

    /// Settling time of a damper lowered by the common rail, in seconds.
    pub(crate) fn rail_settling_time(self) -> f64 {
        match self {
            Self::Wedge => 0.008,
            Self::Hybrid => 0.006,
            Self::Flat => 0.0045,
        }
    }
}

pub(crate) struct FeltBank {
    shaped: [bool; KPB],
    reference: F4,
    seated_loss: F4,
    seating: F4,
    reverse: [F4; MAX_STRINGS],
    stagger: [F4; MAX_STRINGS],
    softness: F4,
    integration_step: [F4; MAX_STRINGS],
    integration_pole: F4,
    displacement: [F4; MAX_STRINGS],
}

#[derive(Clone, Copy)]
pub(crate) struct Contact {
    overlap: F4,
    pub(crate) pressure: F4,
    seated: F4,
    grazing: F4,
    clearance: F4,
}

impl Contact {
    /// The felt loads the seat most quickly in the middle of compression.
    /// Use the slope of the smooth pressure curve, normalized to unit peak.
    pub(crate) fn landing(self, closing_speed: F4) -> F4 {
        F4::splat(4.0) * self.overlap * (F4::splat(1.0) - self.overlap) * closing_speed
    }
}

/// Short sympathetic aftersound excited as the felt takes energy from the
/// string. The Yamaha C5 release recordings favour the sixth partial in the
/// wound bass, the octave in the middle and the fundamental above it.
pub(crate) fn release_modes(key: &KeyParams, fs: f64, pitch: f64) -> [Mode; 3] {
    if key.damper_shape.is_none() {
        return [Mode::default(); 3];
    }
    let note = key.midi as f64;
    let bass = interp(note, &[(40.0, 1.0), (51.0, 0.0)], false);
    let treble = interp(note, &[(59.0, 0.0), (72.0, 1.0)], false);
    let high_gain = interp(note, &[(66.0, 0.48), (72.0, 0.32), (78.0, 0.11), (85.0, 0.19)], false);
    let middle = 1.0 - bass - treble;
    let partial = |n, t60, gain| {
        mode(fs, pitch * partial_freq(key.f1, key.b_inh, n), t60, gain)
    };
    [
        partial(1, 0.72, 0.05 * bass + 0.23 * middle + high_gain * treble),
        partial(2, 0.67, 0.12 * bass + 0.32 * middle + 0.06 * treble),
        partial(6, 0.53, 0.38 * bass),
    ]
}

impl FeltBank {
    pub(crate) fn new() -> Self {
        let zero = F4::zero();
        Self {
            shaped: [false; KPB],
            reference: F4::splat(1.0),
            seated_loss: zero,
            seating: zero,
            reverse: [zero; MAX_STRINGS],
            stagger: [zero; MAX_STRINGS],
            softness: zero,
            integration_step: [zero; MAX_STRINGS],
            integration_pole: zero,
            displacement: [zero; MAX_STRINGS],
        }
    }

    pub(crate) fn install(&mut self, lane: usize, key: &KeyParams, dt: f64, seated_loss: f32) {
        self.shaped[lane] = key.damper_shape.is_some();
        self.reference.set(lane, if self.shaped[lane] { 0.0 } else { 1.0 });
        self.seated_loss.set(lane, if self.shaped[lane] { seated_loss } else { 0.0 });
        let Some(shape) = key.damper_shape else { return };
        let (seat, softness, offset) = match shape {
            Shape::Wedge => (1.48, 4.0, 0.012),
            Shape::Hybrid => (1.55, 5.2, 0.024),
            Shape::Flat => (1.65, 6.4, 0.036),
        };
        self.seating.set(lane, seat);
        self.softness.set(lane, softness);
        let phase = TAU * key.f1 * dt;
        // Integrate the returning velocity wave with a leak to reject drift.
        // Normalizing by the fundamental puts clearance on the local scale of
        // string excursion. It is a proxy for displacement at the damper.
        let pole = (-0.34 * phase).exp();
        self.integration_pole.set(lane, pole as f32);
        // The bridge velocity of the deepest wound strings understates their
        // motion under the wedge. Scale that projection into the felt.
        let bass_projection = 1.25 + 1.80 * ((43.0 - key.midi as f64) / 22.0).clamp(0.0, 1.0);
        for s in 0..key.n_wg {
            let reverse = match shape {
                Shape::Wedge => 0.78,
                Shape::Hybrid if s < 2 => 0.58,
                Shape::Hybrid => 0.15,
                Shape::Flat => 0.0,
            };
            self.reverse[s].set(lane, reverse);
            // The two polarizations of a single string share one clearance.
            self.stagger[s].set(lane, offset * s.min(key.n_struck - 1) as f32);
            let projection = if s >= key.n_struck { 0.45 } else { 1.0 };
            self.integration_step[s].set(lane, (phase * pole.sqrt() * projection * bass_projection) as f32);
        }
    }

    pub(crate) fn clear(&mut self, lane: usize) {
        for displacement in &mut self.displacement {
            displacement.set(lane, 0.0);
        }
    }

    pub(crate) fn has_contact_model(&self) -> bool {
        self.shaped.iter().any(|&shaped| shaped)
    }

    #[inline(always)]
    pub(crate) fn closing_speed(&self, lift_delta: F4, fs: f32) -> F4 {
        // Normalize the per-sample travel to a 4 ms return. Reference lanes
        // track gain instead of lift and do not drive the felt radiation.
        (F4::splat(1.0) - self.reference) * (lift_delta * F4::splat(0.004 * fs)).max(F4::zero())
    }

    #[inline(always)]
    pub(crate) fn contact(&self, lift: F4) -> Contact {
        let one = F4::splat(1.0);
        // Felt remains lightly loaded near half lift, where the measured
        // decay is shorter than that of the nearly clear damper.
        let distance = (lift - F4::splat(0.5)).max(F4::splat(0.5) - lift);
        let mid_travel = (one - F4::splat(4.0) * distance).max(F4::zero());
        let seating_lift = lift - F4::splat(0.024) * mid_travel;
        let overlap = (one - seating_lift * self.seating).max(F4::zero());
        let pressure = overlap * overlap * (F4::splat(3.0) - F4::splat(2.0) * overlap);
        let seated = self.seated_loss * pressure;
        // Half lift retains some edge contact. As the damper clears the
        // strings, taper that contact out before the pedal reaches its stop.
        // At roughly three-quarter lift, recorded repeats decay like full lift.
        let edge = ((F4::splat(0.79) - lift) * F4::splat(5.0)).max(F4::zero()).min(one);
        let edge = edge * edge * (F4::splat(3.0) - F4::splat(2.0) * edge);
        let above_seat = (lift - F4::splat(0.58)).max(F4::zero());
        Contact {
            overlap,
            pressure,
            seated: seated + self.reference * (one - lift),
            grazing: (self.seated_loss - seated) * (one - lift * lift) * edge,
            clearance: lift * (F4::splat(0.10) + lift * (F4::splat(0.31) + F4::splat(2.0) * above_seat)),
        }
    }

    #[inline(always)]
    pub(crate) fn loss(&mut self, string: usize, wave: F4, contact: Contact) -> F4 {
        let motion = self.displacement[string] * self.integration_pole + wave * self.integration_step[string];
        self.displacement[string] = motion;
        let reach = motion.max(-motion * self.reverse[string]);
        let compression = ((reach - contact.clearance - self.stagger[string]) * self.softness)
            .max(F4::zero())
            .min(F4::splat(1.0));
        // Light contact dissipates energy as soon as the string reaches the
        // felt. Deeper compression adds loss as more fibres engage.
        contact.seated + contact.grazing * compression * F4::splat(0.5) * (F4::splat(1.0) + compression)
    }
}

/// Fibres rubbing over moving strings drive a band-limited near-field sound.
pub(crate) struct FeltNoise {
    coefficients: [f32; 2],
    state: [f32; 2],
    seed: u32,
}

impl FeltNoise {
    pub(crate) fn new(fs: f64) -> Self {
        Self {
            coefficients: [510.0, 4_200.0].map(|hz| (-(-TAU * hz / fs).exp_m1()) as f32),
            state: [0.0; 2],
            seed: 0x7C29_D3F1,
        }
    }

    pub(crate) fn reset(&mut self) {
        self.state = [0.0; 2];
    }

    pub(crate) fn step(&mut self, drive: [f32; 2], level: f32) -> [f32; 2] {
        let total = drive[0] + drive[1];
        if total < 1e-8 || level == 0.0 {
            self.reset();
            return [0.0; 2];
        }
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        let sample = self.seed as f32 * (2.0 / u32::MAX as f32) - 1.0;
        for (state, coefficient) in self.state.iter_mut().zip(self.coefficients) {
            *state += coefficient * (sample - *state);
        }
        // Bound the shared pickup when many dampers close on a loud chord.
        let friction = 4.0 * level * (self.state[1] - self.state[0]) / (1.0 + 12.0 * total);
        drive.map(|side| friction * side)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design::Unison;

    #[test]
    fn half_lift_only_damps_excursions_that_reach_the_felt() {
        let key = Unison::Acoustic.key_params(67);
        let mut felt = FeltBank::new();
        felt.install(0, &key, 1.0 / 48_000.0, 0.12);
        let contact = felt.contact(F4::splat(0.65));
        let check = |felt: &mut FeltBank, string, motion| {
            felt.displacement[string] = F4::splat(motion);
            felt.loss(string, F4::zero(), contact).get(0)
        };

        assert_eq!(check(&mut felt, 0, 0.06), 0.0);
        assert_eq!(check(&mut felt, 0, -0.2), 0.0);
        let contact_loss = check(&mut felt, 0, 0.26);
        assert!(contact_loss > 0.0);
        assert!(check(&mut felt, 2, 0.26) < contact_loss);
        assert!(check(&mut felt, 0, 1.0) <= 0.12 * (1.0 - 0.65 * 0.65) + f32::EPSILON);

        let open = felt.contact(F4::splat(1.0));
        assert_eq!(felt.loss(0, F4::splat(1.0), open).get(0), 0.0);
        let seated = felt.contact(F4::zero());
        assert_eq!(felt.loss(0, F4::zero(), seated).get(0), 0.12);
    }

    #[test]
    fn damper_geometry_changes_with_register_and_leaves_the_top_keys_open() {
        for (midi, shape) in [(36, Some(Shape::Wedge)), (62, Some(Shape::Hybrid)),
                              (69, Some(Shape::Flat)), (90, None)] {
            assert_eq!(Unison::Acoustic.key_params(midi).damper_shape, shape);
            assert_eq!(Unison::Reference.key_params(midi).damper_shape, None);
        }
        let mut felt = FeltBank::new();
        let bass = Unison::Acoustic.key_params(28);
        felt.install(0, &bass, 1.0 / 48_000.0, 0.3);
        assert_eq!(felt.stagger[0].get(0), felt.stagger[1].get(0));
        let lift = felt.contact(F4::splat(0.7));
        felt.displacement[0] = F4::splat(-0.5);
        assert!(felt.loss(0, F4::zero(), lift).get(0) > 0.0);
        felt.clear(0);
        assert_eq!(felt.loss(0, F4::zero(), lift).get(0), 0.0);
    }
}
