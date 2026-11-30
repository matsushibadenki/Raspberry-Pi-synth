//! Circuit-inspired mixer, four-pole ladder and VCA adapted from Synth's ProphetCore.

#[derive(Default)]
pub(crate) struct Ladder {
    state: [f64; 4],
    previous: f64,
}

impl Ladder {
    pub(crate) fn coefficient(sample_rate: f64, cutoff: f64) -> f64 {
        let g = (std::f64::consts::PI * cutoff.clamp(5.0, sample_rate * 0.2) / sample_rate).tan();
        g / (1.0 + g)
    }

    pub(crate) fn process(&mut self, input: f64, g: f64) -> f64 {
        let resonance = 1.35;
        let g2 = g * g;
        let loop_gain = resonance * g2 * g2;
        let memory = self.state.iter().fold(0.0, |sum, state| sum * g + state) * (1.0 - g);
        let source = ((input + self.previous * 0.08) * 1.4).tanh() * 0.65;
        let excitation = source - resonance * memory;
        let mut signal = excitation / (1.0 + loop_gain);
        for _ in 0..2 {
            let t = (excitation - loop_gain * signal).tanh();
            signal -= (signal - t) / (1.0 + loop_gain * (1.0 - t * t));
        }

        for state in &mut self.state {
            let delta = (signal - *state) * g;
            signal = *state + delta;
            *state = signal + delta;
        }
        self.previous = signal;
        signal
    }
}
