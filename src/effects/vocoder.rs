//! Two-input channel vocoder with a shared analysis envelope for both sides.

use crate::audio::{
    StereoFrame64,
    filter_bank::{BandSpec, Bandpass, EnvelopeFollower, valid_rate},
};
use crate::ramp::Ramp;
use serde::{Deserialize, Serialize};

const DEFAULT_BANDS: usize = 16;
const MAX_BANDS: usize = 32;
const NOISE_SEED: u32 = 0xc031_aba5;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct VocoderSettings {
    pub attack_ms: f64,
    pub release_ms: f64,
    pub modulator_gain_db: f64,
    pub carrier_gain_db: f64,
    pub wet_gain_db: f64,
    pub mix: f64,
    pub unvoiced_mix: f64,
}

impl Default for VocoderSettings {
    fn default() -> Self {
        Self {
            attack_ms: 6.0,
            release_ms: 65.0,
            modulator_gain_db: 0.0,
            carrier_gain_db: 0.0,
            wet_gain_db: 12.0,
            mix: 1.0,
            unvoiced_mix: 0.12,
        }
    }
}

struct VocoderBand {
    filter: Bandpass<3>,
    envelope: EnvelopeFollower,
    sibilant: bool,
}

/// A mono modulator controls the spectral envelope of a stereo carrier.
/// Rendering is causal and needs no temporary allocations or block lookahead.
pub struct Vocoder {
    bands: Box<[VocoderBand]>,
    noise_filter: Bandpass<1>,
    noise_state: u32,
    noise_gain: f64,
    modulator_gain: f64,
    carrier_gain: f64,
    wet_gain: f64,
    mix: Ramp,
    smooth_frames: u32,
}

impl Vocoder {
    pub fn new(rate: u32, settings: VocoderSettings) -> Option<Self> {
        if !valid_rate(rate) {
            return None;
        }
        let highest = (f64::from(rate) * 0.38).min(9_000.0);
        let step = (highest / 120.0).powf(1.0 / (DEFAULT_BANDS - 1) as f64);
        let width = step.sqrt() - step.sqrt().recip();
        let bands: [BandSpec; DEFAULT_BANDS] = std::array::from_fn(|i| {
            let center_hz = 120.0 * step.powi(i as i32);
            BandSpec {
                center_hz,
                bandwidth_hz: center_hz * width,
            }
        });
        Self::with_bands(rate, settings, &bands)
    }

    pub fn with_bands(rate: u32, settings: VocoderSettings, bands: &[BandSpec]) -> Option<Self> {
        if !(1..=MAX_BANDS).contains(&bands.len())
            || ![
                settings.modulator_gain_db,
                settings.carrier_gain_db,
                settings.wet_gain_db,
            ]
            .iter()
            .all(|gain| (-24.0..=24.0).contains(gain))
            || ![settings.mix, settings.unvoiced_mix]
                .iter()
                .all(|mix| (0.0..=1.0).contains(mix))
        {
            return None;
        }
        let fs = f64::from(rate);
        let sibilance_hz = (fs * 0.27).min(3_000.0);
        let bands = bands
            .iter()
            .map(|&band| {
                Some(VocoderBand {
                    filter: Bandpass::new(rate, band)?,
                    envelope: EnvelopeFollower::new(rate, settings.attack_ms, settings.release_ms)?,
                    sibilant: band.center_hz >= sibilance_hz,
                })
            })
            .collect::<Option<_>>()?;
        let noise_filter = Bandpass::new(
            rate,
            BandSpec {
                center_hz: (fs * 0.36).min(6_500.0),
                bandwidth_hz: (fs * 0.32).min(4_600.0),
            },
        )?;
        let gain = |db| 10.0_f64.powf(db / 20.0);
        Some(Self {
            bands,
            noise_gain: settings.unvoiced_mix
                * (3.0 / noise_filter.white_noise_power_gain()).sqrt(),
            noise_filter,
            noise_state: NOISE_SEED,
            modulator_gain: gain(settings.modulator_gain_db),
            carrier_gain: gain(settings.carrier_gain_db),
            wet_gain: gain(settings.wet_gain_db),
            mix: Ramp::new(settings.mix),
            smooth_frames: rate.div_ceil(100),
        })
    }

    /// Overwrites the carrier with the result. A mismatch leaves state intact.
    pub fn process(&mut self, modulator: &[f64], carrier: &mut [StereoFrame64]) -> bool {
        if modulator.len() != carrier.len() {
            return false;
        }
        for (&voice, frame) in modulator.iter().zip(carrier) {
            *frame = self.process_frame(voice, *frame);
        }
        true
    }

    pub fn process_frame(&mut self, modulator: f64, carrier: StereoFrame64) -> StereoFrame64 {
        let sanitize = |sample: f64| {
            if sample.is_finite() {
                sample.clamp(-16.0, 16.0)
            } else {
                0.0
            }
        };
        let dry = carrier.map(sanitize);
        let mix = self.mix.tick();
        let input = [
            sanitize(modulator) * self.modulator_gain,
            dry[0] * self.carrier_gain,
            dry[1] * self.carrier_gain,
        ];
        let mut wet = [0.0; 2];
        let mut low = 0.0_f64;
        let mut high = 0.0_f64;
        for band in &mut self.bands {
            let [voice, left, right] = band.filter.process(input);
            let level = band.envelope.process(voice);
            wet[0] += left * level;
            wet[1] += right * level;
            if band.sibilant {
                high = high.max(level);
            } else {
                low = low.max(level);
            }
        }
        let noise = if self.noise_gain == 0.0 {
            0.0
        } else {
            self.noise_state ^= self.noise_state << 13;
            self.noise_state ^= self.noise_state >> 17;
            self.noise_state ^= self.noise_state << 5;
            let white = f64::from(self.noise_state as i32) * (1.0 / 2_147_483_648.0);
            let [shaped] = self.noise_filter.process([white]);
            shaped * (high - 0.65 * low).max(0.0) * self.noise_gain
        };
        std::array::from_fn(|i| (1.0 - mix) * dry[i] + mix * self.wet_gain * (wet[i] + noise))
    }

    /// Glide between dry and wet over about 10 ms, retaining filter history.
    pub fn set_mix(&mut self, mix: f64) {
        if (0.0..=1.0).contains(&mix) {
            self.mix.set(mix, self.smooth_frames);
        }
    }

    pub fn reset(&mut self) {
        self.mix = Ramp::new(self.mix.target);
        for band in &mut self.bands {
            band.filter.reset();
            band.envelope.reset();
        }
        self.noise_filter.reset();
        self.noise_state = NOISE_SEED;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    #[test]
    fn speech_band_envelope_shapes_matching_carrier_band() {
        for rate in [48_000, 384_000] {
            let bands = [
                BandSpec {
                    center_hz: 500.0,
                    bandwidth_hz: 100.0,
                },
                BandSpec {
                    center_hz: 4_000.0,
                    bandwidth_hz: 800.0,
                },
            ];
            let settings = VocoderSettings {
                unvoiced_mix: 0.0,
                ..Default::default()
            };
            let mut vocoder = Vocoder::with_bands(rate, settings, &bands).unwrap();
            let mut energy = [0.0; 2];
            for n in 0..rate / 5 {
                let time = f64::from(n) / f64::from(rate);
                let voice = (TAU * 500.0 * time).sin();
                let other = (TAU * 4_000.0 * time).sin();
                let out = vocoder.process_frame(0.4 * voice, [0.2 * voice, 0.2 * other]);
                if n >= rate / 10 {
                    energy[0] += out[0] * out[0];
                    energy[1] += out[1] * out[1];
                }
            }
            assert!(
                energy[0] > 0.0 && energy[0] > 100.0 * energy[1],
                "{rate}: {energy:?}"
            );
        }
    }

    #[test]
    fn reset_and_different_block_boundaries_reproduce_the_same_result() {
        let mut vocoder = Vocoder::new(48_000, VocoderSettings::default()).unwrap();
        let modulator: Vec<_> = (0..1_537).map(|i| (i as f64 * 0.78).sin() * 0.4).collect();
        let mut contiguous = vec![[0.3, -0.2]; modulator.len()];
        let mut chunked = contiguous.clone();
        assert!(!vocoder.process(&modulator, &mut []));
        assert!(vocoder.process(&modulator, &mut contiguous));
        vocoder.reset();
        for (voice, carrier) in modulator.chunks(73).zip(chunked.chunks_mut(73)) {
            assert!(vocoder.process(voice, carrier));
        }
        assert_eq!(contiguous, chunked);
    }
}
