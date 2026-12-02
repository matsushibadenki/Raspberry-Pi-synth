use super::{StereoFrame, invalid};
use std::{io, ops::Range, path::Path, sync::OnceLock};

pub(super) trait Sample: Copy {
    fn normalized(self) -> f64;
    fn from_normalized(value: f64) -> Self;
}

impl Sample for f32 {
    fn normalized(self) -> f64 {
        f64::from(self)
    }
    fn from_normalized(value: f64) -> Self {
        value as f32
    }
}

impl Sample for i32 {
    fn normalized(self) -> f64 {
        f64::from(self) / 2_147_483_648.0
    }
    fn from_normalized(value: f64) -> Self {
        (value * 2_147_483_648.0).round() as i32
    }
}

#[derive(Debug, Clone)]
pub(super) enum Samples {
    Float(Vec<StereoFrame>),
    Pcm32(Vec<[i32; 2]>),
}

impl Samples {
    fn len(&self) -> usize {
        match self {
            Self::Float(v) => v.len(),
            Self::Pcm32(v) => v.len(),
        }
    }
}

/// An owned mono (duplicated) or stereo clip at its original sample rate.
#[derive(Debug, Clone)]
pub struct Clip {
    rate: u32,
    pub(super) samples: Samples,
    float_view: OnceLock<Vec<StereoFrame>>,
}

impl Clip {
    pub fn new(rate: u32, frames: Vec<StereoFrame>) -> io::Result<Self> {
        if frames.iter().flatten().any(|x| !x.is_finite()) {
            return Err(invalid("non-finite clip sample"));
        }
        Self::from_samples(rate, Samples::Float(frames))
    }

    pub fn from_pcm32(rate: u32, frames: Vec<[i32; 2]>) -> io::Result<Self> {
        Self::from_samples(rate, Samples::Pcm32(frames))
    }

    fn from_samples(rate: u32, samples: Samples) -> io::Result<Self> {
        if !(1..=384_000).contains(&rate) {
            return Err(invalid("invalid clip rate"));
        }
        Ok(Self {
            rate,
            samples,
            float_view: OnceLock::new(),
        })
    }

    pub fn sample_rate(&self) -> u32 {
        self.rate
    }
    pub fn frame_count(&self) -> usize {
        self.samples.len()
    }

    /// Compatibility Float32 view. For integer clips the first call allocates offline.
    pub fn frames(&self) -> &[StereoFrame] {
        match &self.samples {
            Samples::Float(frames) => frames,
            Samples::Pcm32(frames) => self.float_view.get_or_init(|| {
                frames
                    .iter()
                    .map(|frame| frame.map(|x| x.normalized() as f32))
                    .collect()
            }),
        }
    }

    /// Borrow the original signed PCM32 words without decoding or allocation.
    pub fn pcm32_frames(&self) -> Option<&[[i32; 2]]> {
        match &self.samples {
            Samples::Pcm32(frames) => Some(frames),
            _ => None,
        }
    }

    pub fn trim(&mut self, range: Range<usize>) -> io::Result<()> {
        self.validate(&range)?;
        fn trim<T>(frames: &mut Vec<T>, range: Range<usize>) {
            frames.truncate(range.end);
            frames.drain(..range.start);
        }
        self.float_view.take();
        match &mut self.samples {
            Samples::Float(v) => trim(v, range),
            Samples::Pcm32(v) => trim(v, range),
        }
        Ok(())
    }

    pub fn cut(&mut self, range: Range<usize>) -> io::Result<()> {
        self.cut_with_crossfade(range, 0)
    }

    pub fn cut_with_crossfade(&mut self, range: Range<usize>, overlap: usize) -> io::Result<()> {
        self.validate(&range)?;
        if overlap > range.start || overlap > self.frame_count() - range.end {
            return Err(invalid("cut crossfade exceeds the surrounding audio"));
        }
        fn cut<T: Sample>(frames: &mut Vec<[T; 2]>, range: Range<usize>, overlap: usize) {
            let left = range.start - overlap;
            for i in 0..overlap {
                let amount = (i + 1) as f64 / (overlap + 1) as f64;
                frames[left + i] =
                    super::interpolate(frames[left + i], frames[range.end + i], amount)
                        .map(T::from_normalized);
            }
            frames.drain(range.start..range.end + overlap);
        }
        self.float_view.take();
        match &mut self.samples {
            Samples::Float(v) => cut(v, range, overlap),
            Samples::Pcm32(v) => cut(v, range, overlap),
        }
        Ok(())
    }

    fn validate(&self, range: &Range<usize>) -> io::Result<()> {
        if range.start <= range.end && range.end <= self.frame_count() {
            Ok(())
        } else {
            Err(invalid("edit range outside clip"))
        }
    }

    pub fn read_wav(path: impl AsRef<Path>) -> io::Result<Self> {
        Self::read_wav_limited(path.as_ref(), usize::MAX)
    }

    pub(super) fn read_wav_limited(path: &Path, limit: usize) -> io::Result<Self> {
        Self::decode_wav(hound::WavReader::open(path).map_err(wav_error)?, limit)
    }

    pub(super) fn load_bank_clip(path: &Path, limit: usize) -> io::Result<Self> {
        use std::process::{Command, Stdio};
        if !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("flac"))
        {
            return Self::read_wav_limited(path, limit);
        }
        // Decode during bank preparation. Read the PCM stream directly so a
        // compressed file cannot bypass the existing decoded-frame budget.
        let mut child = Command::new("flac")
            .args([
                "--decode",
                "--stdout",
                "--silent",
                "--force-legacy-wave-format",
                "--",
            ])
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|error| {
                io::Error::new(error.kind(), format!("cannot start FLAC decoder: {error}"))
            })?;
        let input = io::BufReader::new(child.stdout.take().expect("piped decoder output"));
        let decoded = hound::WavReader::new(input)
            .map_err(wav_error)
            .and_then(|reader| Self::decode_wav(reader, limit));
        if decoded.is_err() {
            let _ = child.kill();
        }
        let status = child.wait()?;
        let clip = decoded?;
        if !status.success() {
            return Err(invalid("FLAC decoder failed"));
        }
        Ok(clip)
    }

    fn decode_wav<R: io::Read>(mut reader: hound::WavReader<R>, limit: usize) -> io::Result<Self> {
        use hound::SampleFormat;
        let spec = reader.spec();
        if !matches!(spec.channels, 1 | 2) || !(1..=384_000).contains(&spec.sample_rate) {
            return Err(invalid("expected mono or stereo WAV at up to 384 kHz"));
        }
        let count = reader.duration() as usize;
        if count > limit {
            return Err(invalid("sample bank exceeds its decoded frame limit"));
        }
        match (spec.sample_format, spec.bits_per_sample) {
            (SampleFormat::Int, 32) => Self::from_pcm32(
                spec.sample_rate,
                read_frames(reader.samples::<i32>(), spec.channels, count)?,
            ),
            (SampleFormat::Int, bits @ (8 | 16 | 24)) => {
                let scale = (1u32 << (bits - 1)) as f32;
                Self::new(
                    spec.sample_rate,
                    read_frames(
                        reader.samples::<i32>().map(|x| x.map(|s| s as f32 / scale)),
                        spec.channels,
                        count,
                    )?,
                )
            }
            (SampleFormat::Float, 32) => Self::new(
                spec.sample_rate,
                read_frames(reader.samples::<f32>(), spec.channels, count)?,
            ),
            _ => Err(invalid("unsupported WAV sample format")),
        }
    }

    /// Writes stereo Float32 WAV (the original export API).
    pub fn write_wav(&self, path: impl AsRef<Path>) -> io::Result<()> {
        self.write(path.as_ref(), false)
    }

    /// Retains signed PCM32 on integer takes; other clips use Float32.
    pub fn write_native_wav(&self, path: impl AsRef<Path>) -> io::Result<()> {
        self.write(path.as_ref(), self.pcm32_frames().is_some())
    }

    fn write(&self, path: &Path, integer: bool) -> io::Result<()> {
        let directory = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        if self.frame_count() > (u32::MAX as usize - 128) / 8 {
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
                    sample_format: if integer {
                        hound::SampleFormat::Int
                    } else {
                        hound::SampleFormat::Float
                    },
                },
            )
            .map_err(wav_error)?;
            match &self.samples {
                Samples::Pcm32(frames) if integer => {
                    for &x in frames.iter().flatten() {
                        writer.write_sample(x).map_err(wav_error)?;
                    }
                }
                Samples::Pcm32(frames) => {
                    for &x in frames.iter().flatten() {
                        writer
                            .write_sample(x.normalized() as f32)
                            .map_err(wav_error)?;
                    }
                }
                Samples::Float(frames) => {
                    for &x in frames.iter().flatten() {
                        writer.write_sample(x).map_err(wav_error)?;
                    }
                }
            }
            writer.finalize().map_err(wav_error)?;
        }
        temporary.persist(path).map_err(|error| error.error)?;
        Ok(())
    }
}

fn read_frames<T: Copy>(
    mut samples: impl Iterator<Item = hound::Result<T>>,
    channels: u16,
    count: usize,
) -> io::Result<Vec<[T; 2]>> {
    let mut frames = Vec::new();
    frames.try_reserve_exact(count).map_err(io::Error::other)?;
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
    Ok(frames)
}

fn wav_error(error: hound::Error) -> io::Error {
    match error {
        hound::Error::IoError(error) => error,
        error => invalid(error),
    }
}

/// Bounded, preallocated PCM recording buffer. WAV I/O is offline.
pub struct Recorder {
    rate: u32,
    samples: Samples,
    limit: usize,
}

impl Recorder {
    pub fn new(rate: u32, max_frames: usize) -> io::Result<Self> {
        Self::allocate(rate, max_frames, false)
    }

    pub fn new_pcm32(rate: u32, max_frames: usize) -> io::Result<Self> {
        Self::allocate(rate, max_frames, true)
    }

    fn allocate(rate: u32, limit: usize, integer: bool) -> io::Result<Self> {
        if !(1..=384_000).contains(&rate) || limit == 0 {
            return Err(invalid("invalid recording rate or capacity"));
        }
        let samples = if integer {
            let mut v = Vec::new();
            v.try_reserve_exact(limit).map_err(io::Error::other)?;
            Samples::Pcm32(v)
        } else {
            let mut v = Vec::new();
            v.try_reserve_exact(limit).map_err(io::Error::other)?;
            Samples::Float(v)
        };
        Ok(Self {
            rate,
            limit,
            samples,
        })
    }

    pub fn record(&mut self, frames: &[StereoFrame]) -> usize {
        let count = frames.len().min(self.remaining());
        match &mut self.samples {
            Samples::Float(v) => v.extend_from_slice(&frames[..count]),
            Samples::Pcm32(v) => v.extend(
                frames[..count]
                    .iter()
                    .map(|f| f.map(|x| i32::from_normalized(f64::from(x)))),
            ),
        }
        count
    }

    pub fn record_pcm32(&mut self, frames: &[[i32; 2]]) -> usize {
        let count = frames.len().min(self.remaining());
        match &mut self.samples {
            Samples::Pcm32(v) => v.extend_from_slice(&frames[..count]),
            Samples::Float(v) => v.extend(
                frames[..count]
                    .iter()
                    .map(|f| f.map(|x| x.normalized() as f32)),
            ),
        }
        count
    }

    pub fn remaining(&self) -> usize {
        self.limit - self.samples.len()
    }

    pub fn finish(self) -> io::Result<Clip> {
        match self.samples {
            Samples::Float(v) => Clip::new(self.rate, v),
            Samples::Pcm32(v) => Clip::from_pcm32(self.rate, v),
        }
    }
}
