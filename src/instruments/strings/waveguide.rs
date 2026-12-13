//! Two-segment bowed string with a nonlinear bow junction.

use super::profile::BowProfile;
use crate::ramp::Ramp;

#[derive(Default)]
struct Reflection {
    previous: f32,
}

impl Reflection {
    fn apply(&mut self, incoming: f32, loss: f32) -> f32 {
        let filtered = incoming + (self.previous - incoming) * loss;
        self.previous = incoming;
        -0.996 * filtered
    }
}

// A lossy bridge termination and a history-dependent rosin contact.
#[derive(Clone, Copy)]
pub(super) struct BowJunction {
    bridge_pole: f32,
    bridge_load: f32,
    bridge_delay: f32,
    bridge_memory: f32,
    slip_pole: f32,
    slip_history: f32,
    grip: f32,
    note_pressure: Ramp,
}

impl BowJunction {
    pub(super) fn new(rate: f32, profile: BowProfile) -> Self {
        let bridge_pole = super::smoothing(rate, profile.bridge_seconds);
        Self {
            bridge_pole,
            bridge_load: profile.bridge_load,
            bridge_delay: profile.bridge_load * (1.0 - bridge_pole) / bridge_pole,
            bridge_memory: 0.0,
            slip_pole: super::smoothing(rate, profile.slip_seconds),
            slip_history: 0.0,
            grip: profile.grip,
            note_pressure: Ramp::new(0.0),
        }
    }

    fn reflect(&mut self, wave: f32) -> f32 {
        self.bridge_memory += self.bridge_pole * (wave - self.bridge_memory);
        // Both terms are passive reflections. The pole models losses into the bridge/body.
        wave + self.bridge_load * (self.bridge_memory - wave)
    }

    fn friction(&mut self, mismatch: f32, breakaway: f32, stuck: &mut bool) -> f32 {
        let speed = mismatch.abs();
        let heating = if *stuck { 0.0 } else { (speed * 3.0).min(1.0) };
        self.slip_history += self.slip_pole * (heating - self.slip_history);
        let pressure_gain = 1.0 + 0.65 * self.note_pressure.tick() as f32;
        let traction = (self.grip * breakaway) * (1.0 - 0.34 * self.slip_history) * pressure_gain;
        let threshold = if *stuck { traction } else { 0.62 * traction };
        *stuck = speed <= threshold;
        if *stuck {
            mismatch
        } else {
            let dynamic = (0.24 + 0.58 / (1.0 + 7.0 * speed)) * traction;
            mismatch.signum() * dynamic.min(speed)
        }
    }
}

pub(super) struct Waveguide {
    to_bridge: Box<[f32]>,
    to_finger: Box<[f32]>,
    mask: usize,
    cursor: usize,
    history: usize,
    bridge: Reflection,
    finger: Reflection,
    bridge_dc: f32,
    radiation: f32,
    stuck: bool,
    bow: Option<BowJunction>,
    pub(super) active: bool,
}

impl Waveguide {
    pub(super) fn new(length: usize, bow: Option<BowJunction>) -> Self {
        debug_assert!(length.is_power_of_two());
        Self {
            to_bridge: vec![0.0; length].into_boxed_slice(),
            to_finger: vec![0.0; length].into_boxed_slice(),
            mask: length - 1,
            cursor: 0,
            history: 0,
            bridge: Reflection::default(),
            finger: Reflection::default(),
            bridge_dc: 0.0,
            radiation: 0.0,
            stuck: false,
            bow,
            active: false,
        }
    }

    pub(super) fn start(&mut self, active: bool) {
        // History bounds prevent stale samples on retrigger without clearing the buffers.
        self.history = 0;
        self.bridge = Reflection::default();
        self.finger = Reflection::default();
        self.bridge_dc = 0.0;
        self.radiation = 0.0;
        self.stuck = false;
        if let Some(bow) = &mut self.bow {
            bow.bridge_memory = 0.0;
            bow.slip_history = 0.0;
            bow.note_pressure = Ramp::new(0.0);
        }
        self.active = active;
    }

    pub(super) fn set_note_pressure(&mut self, amount: f64, frames: u32) {
        if let Some(bow) = &mut self.bow {
            bow.note_pressure.set(amount, frames);
        }
    }

    #[cfg(test)]
    pub(super) fn history_frames(&self) -> usize {
        self.history
    }

    fn read(&self, line: &[f32], delay: f32) -> f32 {
        let whole = delay as usize;
        let fraction = delay - whole as f32;
        let index = self.cursor.wrapping_sub(whole);
        let recent = if whole <= self.history {
            line[index & self.mask]
        } else {
            0.0
        };
        let older = if whole < self.history {
            line[index.wrapping_sub(1) & self.mask]
        } else {
            0.0
        };
        recent + fraction * (older - recent)
    }

    pub(super) fn sample(
        &mut self,
        period: f32,
        contact: f32,
        bow_velocity: f32,
        pressure: f32,
        brightness: f32,
        inverse_rate: f32,
    ) -> f32 {
        // The two round-trip delays add up to one period. Compensate the
        // low-frequency delay of the two reflection filters.
        let loss = 0.39 - 0.27 * brightness;
        let bridge_load_delay = self.bow.as_ref().map_or(0.0, |bow| bow.bridge_delay);
        let length = period - 2.0 * loss - bridge_load_delay;
        let minimum = (length * 0.35).clamp(1.0, 2.0);
        let bridge_delay = (length * contact).clamp(minimum, length - minimum);
        let finger_delay = length - bridge_delay;
        let mut from_bridge = self
            .bridge
            .apply(self.read(&self.to_bridge, bridge_delay), loss);
        let from_finger = self
            .finger
            .apply(self.read(&self.to_finger, finger_delay), loss);
        if let Some(bow) = &mut self.bow {
            from_bridge = bow.reflect(from_bridge);
        }
        let mismatch = bow_velocity - (from_bridge + from_finger);

        // In the sticking region the bow cancels the mismatch. Sliding uses a
        // lower velocity-dependent transfer and a smaller recapture threshold.
        let breakaway = (0.55 * pressure) * (0.5 + 3.5 * contact);
        let transfer = if let Some(bow) = &mut self.bow {
            bow.friction(mismatch, breakaway, &mut self.stuck)
        } else {
            let threshold = if self.stuck {
                breakaway
            } else {
                0.72 * breakaway
            };
            self.stuck = mismatch.abs() <= threshold;
            if self.stuck {
                mismatch
            } else {
                mismatch.signum() * (0.72 * breakaway) / (1.0 + 2.2 * mismatch.abs())
            }
        };

        let toward_bridge = from_finger + transfer;
        self.to_finger[self.cursor] = from_bridge + transfer;
        self.to_bridge[self.cursor] = toward_bridge;
        let radiation_delay = bridge_delay * 0.5;
        let at_bridge = if radiation_delay < 1.0 {
            toward_bridge + radiation_delay * (self.read(&self.to_bridge, 1.0) - toward_bridge)
        } else {
            self.read(&self.to_bridge, radiation_delay)
        };
        self.cursor = (self.cursor + 1) & self.mask;
        self.history = (self.history + 1).min(self.mask);

        self.bridge_dc += (at_bridge - self.bridge_dc) * (170.0 * inverse_rate);
        self.radiation += (at_bridge - self.bridge_dc - self.radiation)
            * ((16_000.0 + 14_000.0 * brightness) * inverse_rate);
        self.radiation
    }
}
