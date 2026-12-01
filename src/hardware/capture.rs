//! Blocking ALSA capture intended for a dedicated recording thread or command.

use super::pcm::RATES;
use crate::sampler::{Clip, Recorder};
use alsa::{
    Direction, ValueOr,
    pcm::{Access, Format, HwParams, IO, PCM},
};
use std::{error::Error, io};

#[derive(Clone, Copy)]
pub enum CaptureFormat {
    S16,
    S32,
}

/// Records an exact number of mono or stereo frames using signed 16-bit ALSA
/// capture. An overrun or device error aborts the take.
pub fn record_clip(
    device: &str,
    rate: u32,
    channels: u32,
    frames: usize,
) -> Result<Clip, Box<dyn Error + Send + Sync>> {
    record_clip_with_format(device, rate, channels, frames, CaptureFormat::S16)
}

pub fn record_clip_with_format(
    device: &str,
    rate: u32,
    channels: u32,
    frames: usize,
    format: CaptureFormat,
) -> Result<Clip, Box<dyn Error + Send + Sync>> {
    if !matches!(channels, 1 | 2) || !RATES.contains(&rate) || !(1..=32_000_000).contains(&frames) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid capture rate, channels or frame count",
        )
        .into());
    }
    let pcm_format = match format {
        CaptureFormat::S16 => Format::s16(),
        CaptureFormat::S32 => Format::s32(),
    };
    let pcm = PCM::new(device, Direction::Capture, false)?;
    {
        let params = HwParams::any(&pcm)?;
        params.set_access(Access::RWInterleaved)?;
        params.set_format(pcm_format)?;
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
    match format {
        CaptureFormat::S16 => capture_frames(
            pcm.io_i16()?,
            channels as usize,
            Recorder::new(rate, frames)?,
            |x| f32::from(x) / 32768.0,
            Recorder::record,
        ),
        CaptureFormat::S32 => capture_frames(
            pcm.io_i32()?,
            channels as usize,
            Recorder::new_pcm32(rate, frames)?,
            |x| x,
            Recorder::record_pcm32,
        ),
    }
}

fn capture_frames<T: Copy + Default, S: Copy + Default>(
    capture: IO<'_, T>,
    channels: usize,
    mut recorder: Recorder,
    convert: impl Fn(T) -> S,
    record: impl Fn(&mut Recorder, &[[S; 2]]) -> usize,
) -> Result<Clip, Box<dyn Error + Send + Sync>> {
    let mut input = [T::default(); 2048];
    let mut decoded = [[S::default(); 2]; 1024];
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
            *frame = [convert(samples[0]), convert(samples[channels - 1])];
        }
        record(&mut recorder, &decoded[..read]);
    }
    Ok(recorder.finish()?)
}
