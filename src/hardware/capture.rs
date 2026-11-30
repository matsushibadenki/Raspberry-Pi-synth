//! Blocking ALSA capture intended for a dedicated recording thread or command.

use super::pcm::RATES;
use crate::sampler::{Clip, Recorder};
use alsa::{
    Direction, ValueOr,
    pcm::{Access, Format, HwParams, PCM},
};
use std::{error::Error, io};

/// Records an exact number of mono or stereo frames using signed 16-bit ALSA
/// capture. An overrun or device error aborts the take.
pub fn record_clip(
    device: &str,
    rate: u32,
    channels: u32,
    frames: usize,
) -> Result<Clip, Box<dyn Error + Send + Sync>> {
    if !matches!(channels, 1 | 2) || !RATES.contains(&rate) || !(1..=32_000_000).contains(&frames) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid capture rate, channels or frame count",
        )
        .into());
    }
    let mut recorder = Recorder::new(rate, frames)?;
    let pcm = PCM::new(device, Direction::Capture, false)?;
    {
        let params = HwParams::any(&pcm)?;
        params.set_access(Access::RWInterleaved)?;
        params.set_format(Format::s16())?;
        params.set_channels(channels)?;
        params.set_rate_resample(false)?;
        params.set_rate(rate, ValueOr::Nearest)?;
        pcm.hw_params(&params)?;
        if pcm.hw_params_current()?.get_rate()? != rate {
            return Err(
                io::Error::other("capture device changed the requested sample rate").into(),
            );
        }
    }
    let capture = pcm.io_i16()?;
    let channels = channels as usize;
    let mut input = [0_i16; 2048];
    let mut decoded = [[0.0_f32; 2]; 1024];
    while recorder.remaining() > 0 {
        let count = recorder.remaining().min(decoded.len());
        let read = capture.readi(&mut input[..count * channels])?;
        if read == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "ALSA capture returned no frames",
            )
            .into());
        }
        for (frame, samples) in decoded[..read].iter_mut().zip(input.chunks_exact(channels)) {
            let convert = |sample| f32::from(sample) * (1.0 / 32_768.0);
            *frame = [convert(samples[0]), convert(samples[channels - 1])];
        }
        recorder.record(&decoded[..read]);
    }
    Ok(recorder.finish()?)
}
