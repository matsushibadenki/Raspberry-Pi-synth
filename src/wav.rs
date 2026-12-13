//! Shared streaming WAV I/O for the offline audio commands.

use crate::audio::StereoFrame64;
use hound::{SampleFormat, WavReader, WavSpec, WavWriter};
use std::{
    error::Error,
    fs::File,
    io::{BufReader, BufWriter},
    path::Path,
};

pub type Result<T> = std::result::Result<T, Box<dyn Error>>;
pub type Reader = WavReader<BufReader<File>>;
type Writer<'a> = WavWriter<BufWriter<&'a mut File>>;

pub fn open(path: impl AsRef<Path>) -> Result<Reader> {
    let reader = WavReader::open(path)?;
    let spec = reader.spec();
    if !matches!(spec.channels, 1 | 2)
        || !matches!(
            (spec.sample_format, spec.bits_per_sample),
            (SampleFormat::Float, 32) | (SampleFormat::Int, 8 | 16 | 24 | 32)
        )
    {
        return Err("expected mono or stereo WAV in PCM8/16/24/32 or Float32".into());
    }
    Ok(reader)
}

pub fn frames(reader: &mut Reader) -> impl Iterator<Item = Result<StereoFrame64>> + '_ {
    let spec = reader.spec();
    let mut samples: Box<dyn Iterator<Item = hound::Result<f64>>> = match spec.sample_format {
        SampleFormat::Float => Box::new(reader.samples::<f32>().map(|value| value.map(f64::from))),
        SampleFormat::Int => {
            let scale = f64::from(1_u32 << (spec.bits_per_sample - 1));
            Box::new(
                reader
                    .samples::<i32>()
                    .map(move |value| value.map(|word| f64::from(word) / scale)),
            )
        }
    };
    std::iter::from_fn(move || {
        samples.next().map(|left| {
            let left = left?;
            let right = if spec.channels == 2 {
                samples.next().ok_or("incomplete stereo frame")??
            } else {
                left
            };
            if !left.is_finite() || !right.is_finite() {
                return Err("WAV contains a non-finite sample".into());
            }
            Ok([left, right])
        })
    })
}

pub fn write(
    path: &Path,
    spec: WavSpec,
    render: impl FnOnce(&mut Writer<'_>) -> Result<()>,
) -> Result<()> {
    let directory = path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temp = tempfile::NamedTempFile::new_in(directory)?;
    let mut writer = WavWriter::new(BufWriter::new(temp.as_file_mut()), spec)?;
    render(&mut writer)?;
    writer.finalize()?;
    temp.as_file().sync_all()?;
    temp.persist_noclobber(path)?;
    Ok(())
}

pub fn write_frame(writer: &mut Writer<'_>, frame: StereoFrame64) -> Result<()> {
    let spec = writer.spec();
    let samples = &frame[..usize::from(spec.channels)];
    match spec.sample_format {
        SampleFormat::Float => {
            for &sample in samples {
                writer.write_sample(sample as f32)?;
            }
        }
        SampleFormat::Int => {
            let scale = f64::from(1_u32 << (spec.bits_per_sample - 1));
            for &sample in samples {
                writer.write_sample((sample * scale).round().clamp(-scale, scale - 1.0) as i32)?;
            }
        }
    }
    Ok(())
}
