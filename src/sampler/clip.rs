use super::{StereoFrame, invalid};
use std::{io, ops::Range, path::Path};

/// An owned mono (duplicated) or stereo clip at its original sample rate.
#[derive(Debug, Clone)]
pub struct Clip {
    rate: u32,
    frames: Vec<StereoFrame>,
}

impl Clip {
    pub fn new(rate: u32, frames: Vec<StereoFrame>) -> io::Result<Self> {
        if !(1..=384_000).contains(&rate)
            || frames.iter().flatten().any(|sample| !sample.is_finite())
        {
            return Err(invalid("invalid clip rate or non-finite sample"));
        }
        Ok(Self { rate, frames })
    }

    pub fn sample_rate(&self) -> u32 {
        self.rate
    }

    pub fn frames(&self) -> &[StereoFrame] {
        &self.frames
    }

    /// Keeps the half-open range and discards the rest. Editing is offline.
    pub fn trim(&mut self, range: Range<usize>) -> io::Result<()> {
        self.validate(&range)?;
        self.frames.truncate(range.end);
        self.frames.drain(..range.start);
        Ok(())
    }

    /// Removes the half-open range and joins the surrounding audio.
    pub fn cut(&mut self, range: Range<usize>) -> io::Result<()> {
        self.validate(&range)?;
        self.frames.drain(range);
        Ok(())
    }

    /// Removes a range and blends the adjacent audio over the given number
    /// of frames. The resulting clip is shorter by the cut and the overlap.
    pub fn cut_with_crossfade(&mut self, range: Range<usize>, overlap: usize) -> io::Result<()> {
        self.validate(&range)?;
        if overlap > range.start || overlap > self.frames.len() - range.end {
            return Err(invalid("cut crossfade exceeds the surrounding audio"));
        }
        let left = range.start - overlap;
        for i in 0..overlap {
            let amount = (i + 1) as f32 / (overlap + 1) as f32;
            self.frames[left + i] =
                super::interpolate(self.frames[left + i], self.frames[range.end + i], amount);
        }
        self.frames.drain(range.start..range.end + overlap);
        Ok(())
    }

    fn validate(&self, range: &Range<usize>) -> io::Result<()> {
        if range.start <= range.end && range.end <= self.frames.len() {
            Ok(())
        } else {
            Err(invalid("edit range outside clip"))
        }
    }

    /// Reads standard RIFF/WAVE PCM or IEEE float. Mono is duplicated.
    pub fn read_wav(path: impl AsRef<Path>) -> io::Result<Self> {
        Self::read_wav_limited(path.as_ref(), usize::MAX)
    }

    pub(super) fn read_wav_limited(path: &Path, limit: usize) -> io::Result<Self> {
        use hound::SampleFormat;
        let mut reader = hound::WavReader::open(path).map_err(wav_error)?;
        let spec = reader.spec();
        if !matches!(spec.channels, 1 | 2) || !(1..=384_000).contains(&spec.sample_rate) {
            return Err(invalid("expected mono or stereo WAV at up to 384 kHz"));
        }
        let count = reader.duration() as usize;
        if count > limit {
            return Err(invalid("sample bank exceeds its decoded frame limit"));
        }
        let mut frames = Vec::new();
        frames.try_reserve_exact(count).map_err(io::Error::other)?;
        match spec.sample_format {
            SampleFormat::Int => {
                if !matches!(spec.bits_per_sample, 8 | 16 | 24 | 32) {
                    return Err(invalid("unsupported WAV PCM bit depth"));
                }
                let scale = (1_u64 << (spec.bits_per_sample - 1)) as f32;
                read_frames(
                    &mut frames,
                    reader
                        .samples::<i32>()
                        .map(|sample| sample.map(|x| x as f32 / scale)),
                    spec.channels,
                    count,
                )?;
            }
            SampleFormat::Float => {
                read_frames(&mut frames, reader.samples(), spec.channels, count)?
            }
        }
        Self::new(spec.sample_rate, frames)
    }

    /// Writes stereo IEEE float WAV without quantization. The destination is
    /// replaced only after the complete file has been finalized.
    pub fn write_wav(&self, path: impl AsRef<Path>) -> io::Result<()> {
        let path = path.as_ref();
        let directory = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        if self.frames.len() > (u32::MAX as usize - 128) / 8 {
            return Err(invalid("clip exceeds RIFF/WAVE size limit"));
        }
        let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
        {
            let mut writer = hound::WavWriter::new(
                io::BufWriter::new(temporary.as_file_mut()),
                hound::WavSpec {
                    channels: 2,
                    sample_rate: self.rate,
                    bits_per_sample: 32,
                    sample_format: hound::SampleFormat::Float,
                },
            )
            .map_err(wav_error)?;
            for &sample in self.frames.iter().flatten() {
                writer.write_sample(sample).map_err(wav_error)?;
            }
            writer.finalize().map_err(wav_error)?;
        }
        temporary.persist(path).map_err(|error| error.error)?;
        Ok(())
    }
}

fn read_frames(
    frames: &mut Vec<StereoFrame>,
    mut samples: impl Iterator<Item = hound::Result<f32>>,
    channels: u16,
    count: usize,
) -> io::Result<()> {
    let mut next = || {
        samples
            .next()
            .ok_or_else(|| invalid("truncated WAV"))?
            .map_err(wav_error)
    };
    for _ in 0..count {
        let left = next()?;
        let right = if channels == 2 { next()? } else { left };
        frames.push([left, right]);
    }
    Ok(())
}

fn wav_error(error: hound::Error) -> io::Error {
    match error {
        hound::Error::IoError(error) => error,
        error => invalid(error),
    }
}

/// Captures PCM from any source into preallocated storage. The source and the
/// recorder can run on the capture thread. Finalizing and WAV I/O are offline.
pub struct Recorder {
    rate: u32,
    frames: Vec<StereoFrame>,
    limit: usize,
}

impl Recorder {
    pub fn new(rate: u32, max_frames: usize) -> io::Result<Self> {
        if !(1..=384_000).contains(&rate) || max_frames == 0 {
            return Err(invalid("invalid recording rate or capacity"));
        }
        let mut frames = Vec::new();
        frames
            .try_reserve_exact(max_frames)
            .map_err(io::Error::other)?;
        Ok(Self {
            rate,
            frames,
            limit: max_frames,
        })
    }

    /// Returns the number of frames accepted. A short write means the
    /// recording reached its configured capacity.
    pub fn record(&mut self, frames: &[StereoFrame]) -> usize {
        let count = frames.len().min(self.remaining());
        self.frames.extend_from_slice(&frames[..count]);
        count
    }

    pub fn remaining(&self) -> usize {
        self.limit - self.frames.len()
    }

    pub fn finish(self) -> io::Result<Clip> {
        Clip::new(self.rate, self.frames)
    }
}
