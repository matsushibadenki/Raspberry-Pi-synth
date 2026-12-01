//! Bounded windowed-sinc interpolation for pitched and downsampled clips.

use super::clip::Sample;

const TAPS: usize = 24;
const PHASES: usize = 64;
const FIRST: isize = 1 - TAPS as isize / 2;
const STEPS: [f64; 13] = [
    1.0, 1.125, 1.25, 1.5, 2.0, 2.5, 3.0, 4.0, 6.0, 8.0, 12.0, 16.0, 32.0,
];

type Kernel = [[f64; TAPS]; PHASES];

pub(super) struct SincTable {
    kernels: Vec<Kernel>,
}

/// The readable range and optional periodic section of the source.
pub(super) struct Window {
    pub start: usize,
    pub end: usize,
    pub loop_start: Option<usize>,
}

impl SincTable {
    pub fn new() -> Self {
        let kernels = STEPS
            .into_iter()
            .map(|step| {
                let cutoff = 0.90 / step;
                std::array::from_fn(|phase| {
                    let fraction = phase as f64 / PHASES as f64;
                    let mut taps: [f64; TAPS] = std::array::from_fn(|tap| {
                        let distance = (FIRST + tap as isize) as f64 - fraction;
                        let phase = std::f64::consts::PI * distance * cutoff;
                        let sinc = if phase == 0.0 {
                            1.0
                        } else {
                            phase.sin() / phase
                        };
                        let window =
                            0.5 + 0.5 * (std::f64::consts::TAU * distance / TAPS as f64).cos();
                        sinc * window
                    });
                    let sum: f64 = taps.iter().sum();
                    taps.iter_mut().for_each(|tap| *tap /= sum);
                    taps
                })
            })
            .collect();
        Self { kernels }
    }

    /// The kernel stays fixed for the voice, including during pitch modulation.
    pub fn select(max_step: f64) -> Option<usize> {
        (max_step > 1.0).then(|| {
            STEPS
                .partition_point(|&step| step < max_step)
                .min(STEPS.len() - 1)
        })
    }

    pub fn sample<T: Sample>(
        &self,
        kernel: usize,
        frames: &[[T; 2]],
        position: f64,
        window: Window,
    ) -> [f64; 2] {
        let phase = ((position.fract() * PHASES as f64) as usize).min(PHASES - 1);
        let weights = &self.kernels[kernel][phase];
        let first = position as isize + FIRST;
        let mut sum = [0.0; 2];
        if first >= window.start as isize && first + TAPS as isize <= window.end as isize {
            for (frame, &weight) in frames[first as usize..first as usize + TAPS]
                .iter()
                .zip(weights)
            {
                sum[0] += frame[0].normalized() * weight;
                sum[1] += frame[1].normalized() * weight;
            }
        } else {
            for (tap, &weight) in weights.iter().enumerate() {
                let index = first + tap as isize;
                let index = if index < window.start as isize || index >= window.end as isize {
                    match window.loop_start {
                        Some(start) if index >= window.end as isize || window.start == start => {
                            let start = start as isize;
                            start + (index - start).rem_euclid(window.end as isize - start)
                        }
                        _ => index.clamp(window.start as isize, window.end as isize - 1),
                    }
                } else {
                    index
                };
                let frame = frames[index as usize];
                sum[0] += frame[0].normalized() * weight;
                sum[1] += frame[1].normalized() * weight;
            }
        }
        sum
    }
}
