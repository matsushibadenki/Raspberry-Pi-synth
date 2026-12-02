//! Lumped reed/lip mechanics and the trumpet mouthpiece cup.
#[derive(Default)]
struct Resonator {
    velocity: f32,
    displacement: f32,
}

impl Resonator {
    fn tick(&mut self, force: f32, tuning: f32, damping: f32) -> (f32, f32) {
        // Trapezoidal integration keeps the damped oscillator stable across rates.
        let velocity = (self.velocity + tuning * (force - self.displacement))
            / (1.0 + tuning * (tuning + damping));
        let displacement = self.displacement + tuning * velocity;
        self.velocity = 2.0 * velocity - self.velocity;
        self.displacement = 2.0 * displacement - self.displacement;
        (velocity, displacement)
    }
}

#[derive(Default)]
pub(super) struct Mouth {
    valve: Resonator,
    cup: Resonator,
    register_pressure: f32,
}

impl Mouth {
    pub(super) fn register(&mut self, wave: f32, opening: f32, loss: f32) -> f32 {
        self.register_pressure += loss * (wave - self.register_pressure);
        // An open register vent shunts the slow pressure component from the bore.
        wave - opening * self.register_pressure
    }

    pub(super) fn clarinet(
        &mut self,
        breath: f32,
        reflected: f32,
        return_wave: f32,
        reed_tuning: f32,
    ) -> f32 {
        let rest_pressure = 0.18 + 0.82 * breath;
        let pressure = (rest_pressure - 0.55 * reflected).clamp(0.0, 1.65);
        let (_, reed) = self.valve.tick(pressure, reed_tuning, 1.45);
        let opening = (1.0 - 0.86 * reed).clamp(0.0, 1.20);
        let steady_flow = (1.0 - 0.86 * rest_pressure) * rest_pressure.sqrt();
        let flow = opening * pressure.sqrt() - steady_flow;
        // Couple the AC flow to the delayed wave with a bounded scattering gain.
        let drive = (0.76 + 0.24 * opening) * return_wave - 0.22 * flow;
        drive / (1.0 + (0.72 + 0.28 * (1.0 - opening)) * drive.abs())
    }

    pub(super) fn trumpet(
        &mut self,
        breath: f32,
        reflected: f32,
        return_wave: f32,
        lip_tuning: f32,
        lip_damping: f32,
        cup_tuning: f32,
    ) -> f32 {
        let pressure = (breath - 0.77 * reflected - 0.19 * self.cup.displacement).clamp(-1.0, 1.80);
        let (velocity, lip) = self.valve.tick(pressure, lip_tuning, lip_damping);
        let opening = (0.09 * breath + 0.72 * lip + 0.32 * velocity).clamp(0.0, 1.40);
        let steady_flow = 0.81 * breath * breath.sqrt();
        let flow = opening * pressure.max(0.0).sqrt() - steady_flow;
        let (cup_flow, _) = self.cup.tick(flow, cup_tuning, 0.95);
        let drive = return_wave + 0.48 * flow + 0.36 * cup_flow;
        drive / (1.0 + (0.72 - 0.32 * breath) * drive.abs())
    }
}
