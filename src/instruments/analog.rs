//! Topology-preserving ladder with selectable responses and saturating feedback.

use crate::{FilterMode, FilterSlope, ramp::Ramp};

const MAX_FEEDBACK: f64 = 4.2;
const FEEDBACK_DRIVE: f64 = 1.6;
const OVERSAMPLE_LIMIT_HZ: f64 = 96_000.0;

pub(crate) const DEFAULT_RESONANCE: f64 = 1.35 / MAX_FEEDBACK;

type TapWeights = [f64; 5];

#[derive(Clone, Copy)]
pub(crate) enum LadderOutput {
    LowPass12,
    LowPass24,
    Weighted(TapWeights),
}

impl LadderOutput {
    pub(crate) fn new(mode: FilterMode, slope: FilterSlope) -> Self {
        use FilterMode::{BandPass, HighPass, LowPass};
        use FilterSlope::{Db12, Db24};

        // Tap n has transfer H^n for a single-pole response H. The high-pass
        // responses expand (1-H)^n. The band-pass responses combine H and 1-H
        // in equal orders and have unity center gain without feedback.
        match (mode, slope) {
            (LowPass, Db12) => Self::LowPass12,
            (LowPass, Db24) => Self::LowPass24,
            (HighPass, Db12) => Self::Weighted([1.0, -2.0, 1.0, 0.0, 0.0]),
            (HighPass, Db24) => Self::Weighted([1.0, -4.0, 6.0, -4.0, 1.0]),
            (BandPass, Db12) => Self::Weighted([0.0, 2.0, -2.0, 0.0, 0.0]),
            (BandPass, Db24) => Self::Weighted([0.0, 0.0, 4.0, -8.0, 4.0]),
        }
    }

    fn weights(self) -> TapWeights {
        match self {
            Self::LowPass12 => [0.0, 0.0, 1.0, 0.0, 0.0],
            Self::LowPass24 => [0.0, 0.0, 0.0, 0.0, 1.0],
            Self::Weighted(weights) => weights,
        }
    }
}

/// One output crossfade shared by all voices in an analog route.
pub(crate) struct LadderOutputFade {
    from: TapWeights,
    target: LadderOutput,
    progress: Ramp,
}

impl LadderOutputFade {
    pub(crate) fn new(output: LadderOutput) -> Self {
        Self {
            from: output.weights(),
            target: output,
            progress: Ramp::new(1.0),
        }
    }

    pub(crate) fn set(&mut self, output: LadderOutput, frames: u32) {
        self.from = self.output().weights();
        self.target = output;
        self.progress = Ramp::new(0.0);
        self.progress.set(1.0, frames);
    }

    pub(crate) fn advance(&mut self, frames: usize) {
        self.progress.advance(frames);
    }

    pub(crate) fn tick(&mut self) -> LadderOutput {
        self.progress.tick();
        self.output()
    }

    pub(crate) fn output(&self) -> LadderOutput {
        let progress = self.progress.value;
        if progress == 1.0 {
            return self.target;
        }
        let target = self.target.weights();
        LadderOutput::Weighted(std::array::from_fn(|i| {
            self.from[i] + progress * (target[i] - self.from[i])
        }))
    }
}

/// Coefficients shared by the voices for the current output sample.
pub(crate) struct LadderFrame {
    cutoff: LadderCutoff,
    feedback: f64,
    feedback_scale: f64,
    input_drive: f64,
}

impl LadderFrame {
    pub(crate) fn new(g: f64, resonance: f64, drive: f64) -> Self {
        let feedback = MAX_FEEDBACK * resonance;
        Self {
            cutoff: LadderCutoff::new(g, feedback),
            feedback,
            feedback_scale: feedback / FEEDBACK_DRIVE,
            input_drive: 1.4 * drive,
        }
    }

    fn cutoff(&self, g: f64) -> LadderCutoff {
        if g == self.cutoff.gain[0] {
            self.cutoff
        } else {
            LadderCutoff::new(g, self.feedback)
        }
    }
}

#[derive(Clone, Copy)]
struct LadderCutoff {
    gain: [f64; 4],
    loop_gain: f64,
    inverse_linear: f64,
    half_curvature: f64,
}

impl LadderCutoff {
    fn new(g: f64, feedback: f64) -> Self {
        let g2 = g * g;
        let feedthrough = g2 * g2;
        let loop_gain = feedback * feedthrough;
        Self {
            gain: [g, g2, g2 * g, feedthrough],
            loop_gain,
            inverse_linear: (1.0 + loop_gain).recip(),
            half_curvature: 0.5 * (6.0 * FEEDBACK_DRIVE * loop_gain * feedthrough),
        }
    }
}

pub(crate) struct Ladder {
    state: [f64; 4],
    oversampling: Option<HalfBand>,
}

impl Ladder {
    pub(crate) fn new(sample_rate: f64) -> Self {
        Self {
            state: [0.0; 4],
            oversampling: (sample_rate <= OVERSAMPLE_LIMIT_HZ).then(HalfBand::default),
        }
    }

    pub(crate) fn angle_scale(sample_rate: f64) -> f64 {
        if sample_rate <= OVERSAMPLE_LIMIT_HZ {
            std::f64::consts::PI / (sample_rate * 2.0)
        } else {
            std::f64::consts::PI / sample_rate
        }
    }

    pub(crate) fn coefficient(sample_rate: f64, cutoff: f64) -> f64 {
        let cutoff = cutoff.clamp(5.0, sample_rate * 0.42);
        let g = (cutoff * Self::angle_scale(sample_rate)).tan();
        g / (1.0 + g)
    }

    pub(crate) fn process(
        &mut self,
        input: f64,
        g: f64,
        frame: &LadderFrame,
        output: &LadderOutput,
    ) -> f64 {
        let state = &mut self.state;
        let step = |state: &mut [f64; 4], input, g| {
            let driven = frame.input_drive * input;
            let square = driven * driven;
            let source = 0.65 * saturate(driven, square);
            Self::step(state, source, frame.cutoff(g), frame, output)
        };
        if let Some(halfband) = &mut self.oversampling {
            halfband.process(input, g, |sample, coefficient| {
                step(state, sample, coefficient)
            })
        } else {
            step(state, input, g)
        }
    }

    fn step(
        state: &mut [f64; 4],
        source: f64,
        cutoff: LadderCutoff,
        frame: &LadderFrame,
        output: &LadderOutput,
    ) -> f64 {
        let LadderCutoff {
            gain,
            loop_gain,
            inverse_linear,
            half_curvature,
        } = cutoff;
        let g = gain[0];
        let [first, second, third, fourth] = *state;
        let second = multiply_add(first, g, second);
        let third = multiply_add(second, g, third);
        let fourth = multiply_add(third, g, fourth);
        let memory = [first, second, third, fourth].map(|value| value * (1.0 - g));
        let feedthrough = gain[3];
        let feedback_memory = memory[3];

        // Solve u + k * sat(d * (G^4 * u + memory)) / d = source.
        // Its derivative is at least one. Start with a linear estimate, refine
        // it with up to two Newton steps, then commit the integrator states.
        let mut signal = (source - frame.feedback * feedback_memory) * inverse_linear;
        if frame.feedback > 0.0 {
            for iteration in 0..2 {
                let scaled = FEEDBACK_DRIVE * (feedthrough * signal + feedback_memory);
                let square = scaled * scaled;
                let (correction, converged) = if square < 9.0 {
                    // The clip and its slope share the same polynomial
                    // denominator. Clear it from the Newton quotient once.
                    let d = multiply_add(9.0, square, 27.0);
                    let clip_numerator = scaled * (27.0 + square);
                    let slope_numerator = 3.0 * (9.0 - square);
                    let residual_numerator =
                        multiply_add(signal - source, d, frame.feedback_scale * clip_numerator);
                    let d_squared = d * d;
                    let denominator =
                        multiply_add(loop_gain * slope_numerator, slope_numerator, d_squared);
                    // The residual is residual_numerator / d. Compare the
                    // squared error bound with the same denominator cleared.
                    (
                        residual_numerator * d / denominator,
                        half_curvature * residual_numerator * residual_numerator
                            <= 1e-12 * d_squared,
                    )
                } else {
                    let residual = signal + frame.feedback_scale * scaled.signum() - source;
                    (residual, half_curvature * residual * residual <= 1e-12)
                };
                signal -= correction;
                if iteration == 0 && converged {
                    break;
                }
            }
        }
        // Each tap is G^n * signal plus the memory already expanded for the
        // feedback solver. Update the four TPT states from those tap values.
        let taps: [f64; 4] = std::array::from_fn(|i| multiply_add(gain[i], signal, memory[i]));
        for (integrator, tap) in state.iter_mut().zip(taps) {
            *integrator = 2.0 * tap - *integrator;
        }
        let [after_first, two_pole, after_third, four_pole] = taps;
        // Every response uses the same running ladder and feedback solution.
        match *output {
            LadderOutput::LowPass12 => two_pole,
            LadderOutput::LowPass24 => four_pole,
            LadderOutput::Weighted([a, b, c, d, e]) => {
                a * signal + b * after_first + c * two_pole + d * after_third + e * four_pole
            }
        }
    }
}

#[inline]
fn multiply_add(left: f64, right: f64, offset: f64) -> f64 {
    #[cfg(target_arch = "aarch64")]
    {
        left.mul_add(right, offset)
    }
    #[cfg(not(target_arch = "aarch64"))]
    {
        left * right + offset
    }
}

// This rational soft clip has a continuous slope at its clipping points.
fn saturate(value: f64, square: f64) -> f64 {
    if square < 9.0 {
        value * (27.0 + square) / (27.0 + 9.0 * square)
    } else {
        value.signum()
    }
}

/// The common low-level range stays within 6e-11 of tanh before output scaling.
pub(crate) fn saturate_voice(input: f64) -> f64 {
    let x = input * 0.35;
    let clipped = if x.abs() <= 0.25 {
        let square = x * x;
        let correction = -1.0 / 3.0
            + square
                * (2.0 / 15.0
                    + square
                        * (-17.0 / 315.0
                            + square * (62.0 / 2_835.0 - square * 1_382.0 / 155_925.0)));
        x + x * square * correction
    } else {
        x.tanh()
    };
    clipped / 0.35
}

// 2x interpolation and decimation using a symmetric Blackman-windowed
// half-band FIR. The two FIRs together delay the low-rate path by seven frames.
#[derive(Default)]
struct HalfBand {
    input: [f64; 8],
    cutoff: [f64; 4],
    even: [f64; 8],
    odd: [f64; 4],
    cursor: usize,
    started: bool,
}

impl HalfBand {
    fn process(&mut self, input: f64, cutoff: f64, mut step: impl FnMut(f64, f64) -> f64) -> f64 {
        let position = self.cursor;
        let cutoff_index = position & 3;
        if !self.started {
            self.cutoff.fill(cutoff);
            self.started = true;
        }
        // Match the cutoff trajectory to the interpolator's 3.5- and
        // 3-frame input positions on its even and odd phases, respectively.
        let odd_cutoff = self.cutoff[(position + 1) & 3];
        let even_cutoff = 0.5 * (self.cutoff[cutoff_index] + odd_cutoff);
        self.cutoff[cutoff_index] = cutoff;
        self.input[position] = input;
        self.even[position] = step(2.0 * side_taps(&self.input, position), even_cutoff);
        let output = side_taps(&self.even, position) + 0.5 * self.odd[position & 3];
        self.odd[position & 3] = step(self.input[(position + 5) & 7], odd_cutoff);
        self.cursor = (position + 1) & 7;
        output
    }
}

fn side_taps(history: &[f64; 8], position: usize) -> f64 {
    let delayed = |frames| history[(position + 8 - frames) & 7];
    0.005_758_479_374_740_353 * (delayed(1) + delayed(6))
        - 0.048_721_125_616_880_94 * (delayed(2) + delayed(5))
        + 0.292_962_646_242_140_6 * (delayed(3) + delayed(4))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::{PI, TAU};

    #[test]
    fn quiet_voice_saturation_matches_tanh() {
        for i in -20_000..=20_000 {
            let input = f64::from(i) * 0.0001;
            let reference = (input * 0.35).tanh() / 0.35;
            assert!((saturate_voice(input) - reference).abs() < 2e-10);
        }
    }

    #[test]
    fn small_loop_gain_converges_to_the_nonlinear_feedback_root() {
        let input_tap = LadderOutput::Weighted([1.0, 0.0, 0.0, 0.0, 0.0]);
        for cutoff in [20.0, 1_200.0, 10_000.0, 20_000.0] {
            let g = Ladder::coefficient(384_000.0, cutoff);
            for feedback in [0.0, 1.35, MAX_FEEDBACK] {
                let prepared = LadderFrame::new(g, feedback / MAX_FEEDBACK, 1.0);
                let mut state = [0.0; 4];
                for frame in 0..4096 {
                    let source = 0.65 * (f64::from(frame) * 0.017).sin();
                    let memory = state.iter().fold(0.0, |sum, s| sum * g + s) * (1.0 - g);
                    let mut serial_state = state;
                    let signal =
                        Ladder::step(&mut state, source, prepared.cutoff, &prepared, &input_tap);
                    let drive = FEEDBACK_DRIVE * (g.powi(4) * signal + memory);
                    let residual = signal
                        + feedback / FEEDBACK_DRIVE * saturate(drive, drive * drive)
                        - source;
                    assert!(
                        residual.abs() < 2e-12,
                        "{cutoff} Hz, feedback {feedback}: {residual}"
                    );
                    let mut tap = signal;
                    for integrator in &mut serial_state {
                        let delta = (tap - *integrator) * g;
                        tap = *integrator + delta;
                        *integrator = tap + delta;
                    }
                    for (expanded, serial) in state.into_iter().zip(serial_state) {
                        assert!((expanded - serial).abs() < 2e-12);
                    }
                }
            }
        }
    }

    #[test]
    fn a_voice_with_cutoff_modulation_uses_its_own_coefficients() {
        let output = LadderOutput::LowPass24;
        for rate in [48_000.0, 384_000.0] {
            let mut individual = Ladder::new(rate);
            let mut shared = Ladder::new(rate);
            for frame in 0..1024 {
                let signal = (f64::from(frame) * 0.057).sin();
                let base = Ladder::coefficient(rate, 1_200.0);
                let cutoff = Ladder::coefficient(rate, 1_200.0 + 1_000.0 * signal);
                let voice_frame = LadderFrame::new(cutoff, 0.8, 3.0);
                let route_frame = LadderFrame::new(base, 0.8, 3.0);
                assert_eq!(
                    individual.process(signal, cutoff, &voice_frame, &output),
                    shared.process(signal, cutoff, &route_frame, &output),
                );
            }
        }
    }

    fn tone_level(
        rate: f64,
        input_hz: f64,
        measured_hz: f64,
        cutoff: f64,
        oversample: bool,
        drive: f64,
        output: LadderOutput,
    ) -> f64 {
        let mut ladder = Ladder::new(rate);
        let coefficient = if oversample || rate > OVERSAMPLE_LIMIT_HZ {
            Ladder::coefficient(rate, cutoff)
        } else {
            ladder.oversampling = None;
            let g = (PI * cutoff / rate).tan();
            g / (1.0 + g)
        };
        let frames = (rate / 10.0) as usize;
        let prepared = LadderFrame::new(coefficient, 0.0, drive);
        let mut real = 0.0;
        let mut imaginary = 0.0;
        for i in 0..2 * frames {
            let time = i as f64 / rate;
            let input = (TAU * input_hz * time).sin() * 0.25;
            let sample = ladder.process(input, coefficient, &prepared, &output);
            if i >= frames {
                let (sin, cos) = (TAU * measured_hz * time).sin_cos();
                real += sample * cos;
                imaginary += sample * sin;
            }
        }
        real.hypot(imaginary) * 2.0 / frames as f64
    }

    #[test]
    fn ladder_stopband_meets_both_slope_settings() {
        for rate in [48_000.0, 384_000.0] {
            for (output, expected) in [
                (LadderOutput::LowPass24, -25.5..-23.0),
                (LadderOutput::LowPass12, -12.8..-11.5),
            ] {
                let lower = tone_level(rate, 2_000.0, 2_000.0, 250.0, true, 1.0, output);
                let upper = tone_level(rate, 4_000.0, 4_000.0, 250.0, true, 1.0, output);
                let slope = 20.0 * (upper / lower).log10();
                assert!(expected.contains(&slope), "{rate}: {slope:.2} dB/oct");
            }
        }
    }

    #[test]
    fn high_pass_and_band_pass_follow_the_expected_skirts() {
        for rate in [48_000.0, 384_000.0] {
            for (slope, high_expected, band_expected) in [
                (FilterSlope::Db12, 11.0..12.5, 4.5..7.5),
                (FilterSlope::Db24, 22.0..25.0, 9.0..15.0),
            ] {
                let level = |frequency, output| {
                    tone_level(rate, frequency, frequency, 1_000.0, true, 1.0, output)
                };
                let high_pass = LadderOutput::new(FilterMode::HighPass, slope);
                let band_pass = LadderOutput::new(FilterMode::BandPass, slope);
                let db = |louder: f64, quieter: f64| 20.0 * (louder / quieter).log10();

                let high_skirt = db(level(250.0, high_pass), level(125.0, high_pass));
                assert!(
                    high_expected.contains(&high_skirt),
                    "{rate} {slope:?}: {high_skirt}"
                );
                assert!(level(4_000.0, high_pass) > level(1_000.0, high_pass));

                let lower_skirt = db(level(250.0, band_pass), level(125.0, band_pass));
                let upper_skirt = db(level(4_000.0, band_pass), level(8_000.0, band_pass));
                assert!(
                    band_expected.contains(&lower_skirt),
                    "{rate} {slope:?}: {lower_skirt}"
                );
                assert!(
                    band_expected.contains(&upper_skirt),
                    "{rate} {slope:?}: {upper_skirt}"
                );
                assert!(level(1_000.0, band_pass) > level(250.0, band_pass));
                assert!(level(1_000.0, band_pass) > level(4_000.0, band_pass));
            }
        }
    }

    #[test]
    fn oversampling_reduces_the_folded_third_harmonic() {
        let output = LadderOutput::LowPass24;
        let direct = tone_level(48_000.0, 11_000.0, 15_000.0, 15_000.0, false, 12.0, output);
        let oversampled = tone_level(48_000.0, 11_000.0, 15_000.0, 15_000.0, true, 12.0, output);
        let reduction = 20.0 * (direct / oversampled).log10();
        assert!(
            reduction > 14.0,
            "folded component reduced by {reduction:.2} dB"
        );
    }

    #[test]
    fn full_resonance_sustains_a_bounded_tone_at_the_cutoff() {
        for rate in [48_000.0, 384_000.0] {
            let cutoff = 1_200.0;
            let coefficient = Ladder::coefficient(rate, cutoff);
            let mut ladder = Ladder::new(rate);
            let output = LadderOutput::LowPass24;
            let prepared = LadderFrame::new(coefficient, 1.0, 1.0);
            ladder.process(0.5, coefficient, &prepared, &output);
            let mut peak = 0.0_f64;
            let mut crossings = 0;
            let mut previous = 0.0;
            for frame in 0..(rate * 0.6) as usize {
                let sample = ladder.process(0.0, coefficient, &prepared, &output);
                assert!(sample.is_finite());
                if frame >= (rate * 0.5) as usize {
                    peak = peak.max(sample.abs());
                    if previous <= 0.0 && sample > 0.0 {
                        crossings += 1;
                    }
                }
                previous = sample;
            }
            assert!((0.02..0.35).contains(&peak), "{rate}: {peak}");
            assert!((118..=122).contains(&crossings), "{rate}: {crossings}");
        }
    }
}
