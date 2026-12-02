//! Native playback discovery, PCM negotiation, encoding, and streaming.

use alsa::ctl::{Ctl, DeviceIter};
use alsa::pcm::{Access, Format, HwParams, IO, PCM};
use alsa::{Direction, ValueOr};
use serde::Serialize;

use crate::audio::{StereoFrame, StereoFrame64};

pub const DEFAULT_RATE: u32 = 48_000;
pub const CHANNELS: usize = 2;
pub const RATES: [u32; 8] = [
    44_100, 48_000, 88_200, 96_000, 176_400, 192_000, 352_800, 384_000,
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Encoding {
    #[default]
    S16,
    S24,
    S32,
}

impl Encoding {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "s16" => Some(Self::S16),
            "s24" => Some(Self::S24),
            "s32" => Some(Self::S32),
            _ => None,
        }
    }

    fn format(self) -> Format {
        match self {
            Self::S16 => Format::S16LE,
            Self::S24 => Format::S243LE,
            Self::S32 => Format::S32LE,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::S16 => "S16_LE",
            Self::S24 => "S24_3LE",
            Self::S32 => "S32_LE",
        }
    }

    pub fn frame_bytes(self) -> usize {
        CHANNELS * self.sample_bytes()
    }

    fn sample_bytes(self) -> usize {
        match self {
            Self::S16 => 2,
            Self::S24 => 3,
            Self::S32 => 4,
        }
    }

    pub fn stereo(self, mono: &[f32], output: &mut [u8]) {
        self.encode(mono.iter().map(|&sample| [sample; 2]), output);
    }

    /// Packs independent left and right samples as interleaved ALSA PCM.
    pub fn stereo_frames(self, frames: &[StereoFrame], output: &mut [u8]) {
        self.encode(frames.iter().copied(), output);
    }

    pub fn stereo_frames_f64(self, frames: &[StereoFrame64], output: &mut [u8]) {
        self.encode(frames.iter().copied(), output);
    }

    fn encode<T: Into<f64>>(
        self,
        source: impl ExactSizeIterator<Item = [T; 2]>,
        output: &mut [u8],
    ) {
        let bytes = self.sample_bytes();
        let scale = match self {
            Self::S32 => 2_147_483_648.0,
            _ => f64::from(i32::MAX >> (32 - 8 * bytes)),
        };
        debug_assert_eq!(output.len(), source.len() * self.frame_bytes());
        for (samples, frame) in source.zip(output.chunks_exact_mut(self.frame_bytes())) {
            for (sample, channel) in samples.into_iter().zip(frame.chunks_exact_mut(bytes)) {
                let packed =
                    ((sample.into().clamp(-1.0, 1.0) * scale).round() as i32).to_le_bytes();
                channel.copy_from_slice(&packed[..bytes]);
            }
        }
    }
}

#[derive(Clone, Copy)]
pub struct Settings {
    pub rate: u32,
    pub encoding: Encoding,
    pub period_override: Option<u32>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            rate: DEFAULT_RATE,
            encoding: Encoding::default(),
            period_override: None,
        }
    }
}

impl Settings {
    fn period(self) -> u32 {
        self.period_override
            .unwrap_or_else(|| (self.rate * 128 + DEFAULT_RATE / 2) / DEFAULT_RATE)
    }
}

#[derive(Clone, Copy)]
pub struct Config {
    pub rate: u32,
    pub period: usize,
    pub buffer: usize,
    pub encoding: Encoding,
}

#[derive(Debug, Serialize)]
pub struct PlaybackDevice {
    pub address: String,
    pub card_name: String,
    pub device_name: String,
}

/// Enumerates native playback devices, skipping cards removed during enumeration.
pub fn playback_devices() -> alsa::Result<Vec<PlaybackDevice>> {
    let mut devices = Vec::new();
    for card in alsa::card::Iter::new() {
        let card = card?;
        let Ok(ctl) = Ctl::from_card(&card, true) else {
            continue;
        };
        let Ok(info) = ctl.card_info() else { continue };
        let card_id = info.get_id()?;
        let card_name = info.get_name()?;
        for device in DeviceIter::new(&ctl) {
            if let Ok(pcm) = ctl.pcm_info(device as u32, 0, Direction::Playback) {
                devices.push(PlaybackDevice {
                    address: format!("hw:CARD={card_id},DEV={device}"),
                    card_name: card_name.to_owned(),
                    device_name: pcm.get_name()?.to_owned(),
                });
            }
        }
    }
    Ok(devices)
}

#[derive(Debug, Serialize)]
pub struct FormatSupport {
    pub format: &'static str,
    pub sample_rates_hz: Vec<u32>,
}

/// Checks joint stereo format and rate constraints on a native device. This
/// refines ALSA's parameters without starting or streaming audio.
pub fn probe_playback(device: &str) -> alsa::Result<Vec<FormatSupport>> {
    probe_playback_pairs(device, 1)
}

pub fn probe_playback_pairs(device: &str, pairs: usize) -> alsa::Result<Vec<FormatSupport>> {
    if !(1..=16).contains(&pairs) {
        return Err(alsa::Error::new(
            "unsupported output pair count",
            libc::EINVAL,
        ));
    }
    if !device.starts_with("hw:") {
        return Err(alsa::Error::new(
            "probe requires a native hw: device",
            libc::EINVAL,
        ));
    }
    let pcm = PCM::new(device, Direction::Playback, true)?;
    let mut support = Vec::new();
    for encoding in [Encoding::S16, Encoding::S24, Encoding::S32] {
        let hw = HwParams::any(&pcm)?;
        hw.set_rate_resample(false)?;
        hw.set_access(Access::RWInterleaved)?;
        hw.set_channels((pairs * CHANNELS) as u32)?;
        if hw.set_format(encoding.format()).is_ok() {
            let sample_rates_hz = RATES
                .into_iter()
                .filter(|&rate| hw.test_rate(rate).is_ok())
                .collect::<Vec<_>>();
            if !sample_rates_hz.is_empty() {
                support.push(FormatSupport {
                    format: encoding.name(),
                    sample_rates_hz,
                });
            }
        }
    }
    Ok(support)
}

pub fn open(device: &str, settings: Settings) -> alsa::Result<(PCM, Config)> {
    open_pairs(device, settings, 1)
}

pub fn open_pairs(device: &str, settings: Settings, pairs: usize) -> alsa::Result<(PCM, Config)> {
    if !(1..=16).contains(&pairs) {
        return Err(alsa::Error::new(
            "unsupported output pair count",
            libc::EINVAL,
        ));
    }
    if !RATES.contains(&settings.rate)
        || settings
            .period_override
            .is_some_and(|value| !(32..=8192).contains(&value))
    {
        return Err(alsa::Error::new(
            "unsupported PCM rate or period",
            libc::EINVAL,
        ));
    }
    let pcm = PCM::new(device, Direction::Playback, false)?;
    let config = {
        let hw = HwParams::any(&pcm)?;
        if settings.rate != DEFAULT_RATE {
            hw.set_rate_resample(false)?;
        }
        hw.set_access(Access::RWInterleaved)?;
        hw.set_format(settings.encoding.format())?;
        hw.set_channels((pairs * CHANNELS) as u32)?;
        hw.set_rate(settings.rate, ValueOr::Nearest)?;
        hw.set_period_size_near(settings.period().into(), ValueOr::Nearest)?;
        hw.set_buffer_size_near((3 * settings.period()).into())?;
        pcm.hw_params(&hw)?;
        let applied = pcm.hw_params_current()?;
        let rate = applied.get_rate()?;
        if rate != settings.rate {
            return Err(alsa::Error::new(
                "PCM did not apply the requested sample rate",
                libc::EINVAL,
            ));
        }
        Config {
            rate,
            period: applied.get_period_size()? as usize,
            buffer: applied.get_buffer_size()? as usize,
            encoding: settings.encoding,
        }
    };
    let sw = pcm.sw_params_current()?;
    sw.set_avail_min(config.period as _)?;
    sw.set_start_threshold(
        config
            .buffer
            .saturating_sub(config.period)
            .max(config.period) as _,
    )?;
    pcm.sw_params(&sw)?;
    drop(sw);
    Ok((pcm, config))
}

pub fn write_block(
    pcm: &PCM,
    io: &IO<'_, u8>,
    samples: &[u8],
    encoding: Encoding,
    xruns: &mut u64,
) -> alsa::Result<()> {
    write_pairs(pcm, io, samples, encoding, 1, xruns)
}

pub fn write_pairs(
    pcm: &PCM,
    io: &IO<'_, u8>,
    samples: &[u8],
    encoding: Encoding,
    pairs: usize,
    xruns: &mut u64,
) -> alsa::Result<()> {
    if !(1..=16).contains(&pairs) {
        return Err(alsa::Error::new(
            "unsupported output pair count",
            libc::EINVAL,
        ));
    }
    write_pcm(
        samples,
        encoding.frame_bytes() * pairs,
        xruns,
        |samples| io.writei(samples),
        |error| pcm.try_recover(error, true),
    )
}

pub fn write_pcm(
    mut samples: &[u8],
    frame_bytes: usize,
    xruns: &mut u64,
    mut write: impl FnMut(&[u8]) -> alsa::Result<usize>,
    mut recover: impl FnMut(alsa::Error) -> alsa::Result<()>,
) -> alsa::Result<()> {
    let mut recovered = false;
    while !samples.is_empty() {
        match write(samples) {
            Ok(0) => return Err(alsa::Error::new("PCM made no progress", libc::EIO)),
            Ok(frames) => samples = &samples[frames * frame_bytes..],
            Err(error) => {
                if error.errno() == libc::EPIPE {
                    *xruns += 1;
                }
                if recovered || device_unavailable(&error) {
                    return Err(error);
                }
                recover(error)?;
                recovered = true;
            }
        }
    }
    Ok(())
}

pub fn device_unavailable(error: &alsa::Error) -> bool {
    matches!(
        error.errno(),
        libc::ENODEV
            | libc::ENOENT
            | libc::ENXIO
            | libc::EIO
            | libc::EBUSY
            | libc::ENOTTY
            | libc::ENODATA
            | libc::EBADFD
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_signed_stereo_in_all_supported_formats() {
        for (encoding, positive, negative) in [
            (Encoding::S16, &[0x00, 0x40][..], &[0x00, 0xc0][..]),
            (
                Encoding::S24,
                &[0x00, 0x00, 0x40][..],
                &[0x00, 0x00, 0xc0][..],
            ),
            (
                Encoding::S32,
                &[0x00, 0x00, 0x00, 0x40][..],
                &[0x00, 0x00, 0x00, 0xc0][..],
            ),
        ] {
            let mut bytes = vec![0; 2 * encoding.frame_bytes()];
            encoding.stereo(&[0.5, -0.5], &mut bytes);
            assert_eq!(bytes, [positive, positive, negative, negative].concat());
        }
    }

    #[test]
    fn alsa_null_accepts_all_rates_and_formats() {
        for rate in RATES {
            for encoding in [Encoding::S16, Encoding::S24, Encoding::S32] {
                let settings = Settings {
                    rate,
                    encoding,
                    ..Settings::default()
                };
                let (pcm, config) = open("null", settings).unwrap();
                let io = pcm.io_bytes();
                assert_eq!(config.rate, rate);
                assert_eq!(config.period, settings.period() as usize);
                assert_eq!(config.buffer, 3 * config.period);
                let mut xruns = 0;
                let mut stereo = vec![0; config.period * encoding.frame_bytes()];
                encoding.stereo(&vec![0.125; config.period], &mut stereo);
                for _ in 0..3 {
                    write_block(&pcm, &io, &stereo, encoding, &mut xruns).unwrap();
                }
                pcm.drain().unwrap();
                assert_eq!(xruns, 0);
            }
        }
    }
}
