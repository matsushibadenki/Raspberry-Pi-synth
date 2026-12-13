//! Sound input workers and bounded playback-side buffering for Vophex.

use crate::monitor::VocoderStatus;
use alsa::{
    Direction, ValueOr,
    pcm::{Access, Format, HwParams, IO, IoFormat, PCM},
};
use raspberry_pi_synth::{
    audio::{StereoFrame, resample::MonoResampler},
    effects::{Vocoder, VocoderSettings},
    wav,
};
use rtrb::{Consumer, Producer, RingBuffer};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::Duration,
};

const CHUNK: usize = 512;
const READ_BATCH: usize = 128;
const MIC_BUFFER_MS: u32 = 8;
const MIC_CAPACITY_MS: u32 = 32;
const WAV_BUFFER_MS: u32 = 24;
const WAV_CAPACITY_MS: u32 = 96;

#[derive(Clone, Copy)]
pub(super) enum Source<'a> {
    Wav(&'a Path),
    Microphone(&'a str),
}

pub(super) struct LiveVocoder {
    effect: Vocoder,
    input: BufferedInput,
}

impl LiveVocoder {
    pub(super) fn start(
        source: Source<'_>,
        mic_rate: u32,
        rate: u32,
        settings: VocoderSettings,
    ) -> wav::Result<Self> {
        let effect = Vocoder::new(rate, settings).ok_or("invalid vocoder settings")?;
        let mic = matches!(source, Source::Microphone(_));
        let (mut producer, input) = BufferedInput::channel(rate, mic);
        match source {
            Source::Wav(path) => {
                let reader = wav::open(path)?;
                if reader.duration() == 0 {
                    return Err("vocoder WAV must contain audio frames".into());
                }
                let name = path.to_owned();
                let mut sender = BlockSender::new(reader.spec().sample_rate, rate)?;
                thread::Builder::new()
                    .name("vocoder-wav".into())
                    .spawn(move || {
                        if let Err(error) = stream_wav(reader, &mut sender, &mut producer) {
                            eprintln!("Vocoder WAV {}: {error}", name.display());
                        }
                    })?;
            }
            Source::Microphone(device) => {
                let mut sender = BlockSender::new(mic_rate, rate)?;
                let health = Arc::clone(&input.capture_health);
                let device = device.to_owned();
                thread::Builder::new()
                    .name("vocoder-mic".into())
                    .spawn(move || {
                        stream_microphone(&device, mic_rate, &mut sender, &mut producer, &health);
                    })?;
            }
        }
        Ok(Self { effect, input })
    }

    pub(super) fn begin_block(&mut self, frames: usize) {
        self.input.begin_block(frames);
    }

    pub(super) fn process(&mut self, stereo: &mut [StereoFrame]) {
        let mut modulator = [0.0; READ_BATCH];
        for chunk in stereo.chunks_mut(READ_BATCH) {
            let samples = &mut modulator[..chunk.len()];
            self.input.read_block(samples);
            for (frame, &sample) in chunk.iter_mut().zip(samples.iter()) {
                *frame = self
                    .effect
                    .process_frame(sample, frame.map(f64::from))
                    .map(|x| x as f32);
            }
        }
    }

    pub(super) fn set_mix(&mut self, mix: f64) {
        self.effect.set_mix(mix);
    }

    pub(super) fn status(&self) -> VocoderStatus {
        self.input.status()
    }

    pub(super) fn reset(&mut self) {
        self.effect.reset();
        if self.input.mic {
            self.input.discard();
        }
    }
}

#[derive(Default)]
struct CaptureHealth {
    epoch: AtomicU64,
    xruns: AtomicU64,
    queue_overruns: AtomicU64,
}

struct BufferedInput {
    consumer: Consumer<f32>,
    staged: [f32; READ_BATCH],
    read: usize,
    end: usize,
    capture_health: Arc<CaptureHealth>,
    seen_epoch: u64,
    mic: bool,
    rate: u32,
    target: usize,
    ready: bool,
    buffer_underflows: u64,
    pair: [f64; 2],
    phase: f64,
    step: f64,
    fade: f64,
    fade_from: f64,
    last: f64,
    fade_step: f64,
}

impl BufferedInput {
    fn channel(rate: u32, mic: bool) -> (Producer<f32>, Self) {
        let (target_ms, capacity_ms) = if mic {
            (MIC_BUFFER_MS, MIC_CAPACITY_MS)
        } else {
            (WAV_BUFFER_MS, WAV_CAPACITY_MS)
        };
        let frames = |ms| (rate * ms / 1_000) as usize;
        let (producer, consumer) = RingBuffer::new(frames(capacity_ms).max(16_384));
        (
            producer,
            Self {
                consumer,
                staged: [0.0; READ_BATCH],
                read: 0,
                end: 0,
                capture_health: Arc::default(),
                seen_epoch: 0,
                mic,
                rate,
                target: frames(target_ms),
                ready: false,
                buffer_underflows: 0,
                pair: [0.0; 2],
                phase: 0.0,
                step: 1.0,
                fade: 0.0,
                fade_from: 0.0,
                last: 0.0,
                fade_step: 500.0 / f64::from(rate),
            },
        )
    }

    fn discard(&mut self) {
        self.trim(self.available());
    }

    fn available(&self) -> usize {
        // Staged samples still contribute to queue latency and clock drift.
        self.consumer.slots() + (self.end - self.read)
    }

    fn status(&self) -> VocoderStatus {
        VocoderStatus {
            source: if self.mic { "microphone" } else { "wav" },
            ready: self.ready,
            buffered_frames: self.available(),
            buffer_underflows: self.buffer_underflows,
            capture_xruns: self
                .mic
                .then(|| self.capture_health.xruns.load(Ordering::Relaxed)),
            capture_queue_overruns: self
                .mic
                .then(|| self.capture_health.queue_overruns.load(Ordering::Relaxed)),
        }
    }

    fn trim(&mut self, count: usize) {
        let staged = count.min(self.end - self.read);
        self.read += staged;
        let queued = count - staged;
        if queued != 0
            && let Ok(chunk) = self.consumer.read_chunk(queued)
        {
            chunk.commit_all();
        }
        self.ready = false;
        self.step = 1.0;
    }

    fn begin_block(&mut self, frames: usize) {
        if self.mic {
            let epoch = self.capture_health.epoch.load(Ordering::Acquire);
            if self.seen_epoch != epoch {
                self.seen_epoch = epoch;
                self.discard();
            }
        }
        let mut available = self.available();
        // Leave room for interpolation and clock correction on larger blocks.
        let target = self
            .target
            .max(frames.saturating_add(32))
            .min(self.consumer.buffer().capacity());
        if self.mic && available > target + self.target {
            self.trim(available - target);
            available = target;
        }
        if !self.ready && available >= target {
            self.ready = true;
            self.fade = 0.0;
            self.fade_from = self.last;
            self.phase = 0.0;
            if self.mic {
                self.pair = std::array::from_fn(|_| self.pop().unwrap());
            }
        }
        if self.mic && self.ready {
            // Average out capture bursts while adjusting the rate of the
            // read pointer as the two hardware clocks drift.
            let error = (available as f64 - target as f64) / target as f64;
            let desired = 1.0 + (0.012 * error).clamp(-0.003, 0.003);
            let weight = frames as f64 / (f64::from(self.rate) * 0.2 + frames as f64);
            self.step += weight * (desired - self.step);
        }
    }

    fn refill(&mut self) -> bool {
        // Publish FIFO consumption once for the whole copy. MIDI can split
        // the render block without forcing another transfer.
        self.end = self.consumer.pop_partial_slice(&mut self.staged).0.len();
        self.read = 0;
        self.end != 0
    }

    fn pop(&mut self) -> Option<f64> {
        if self.read == self.end && !self.refill() {
            return None;
        }
        let sample = self.staged[self.read];
        self.read += 1;
        Some(f64::from(sample))
    }

    fn read_direct(&mut self, samples: &mut [f64]) -> usize {
        let mut written = 0;
        while written < samples.len() {
            if self.read == self.end && !self.refill() {
                break;
            }
            let count = (samples.len() - written).min(self.end - self.read);
            let source = &self.staged[self.read..self.read + count];
            for (out, &sample) in samples[written..written + count].iter_mut().zip(source) {
                *out = f64::from(sample);
            }
            self.read += count;
            written += count;
        }
        written
    }

    fn read_clocked(&mut self, samples: &mut [f64]) -> usize {
        let [mut left, mut right] = self.pair;
        let mut phase = self.phase;
        let step = self.step;
        let mut written = 0;
        while written < samples.len() {
            let mut staged = self.staged[self.read..self.end].iter();
            'output: for out in &mut samples[written..] {
                while phase >= 1.0 {
                    let Some(&sample) = staged.next() else {
                        break 'output;
                    };
                    phase -= 1.0;
                    left = right;
                    right = f64::from(sample);
                }
                *out = left + phase * (right - left);
                phase += step;
                written += 1;
            }
            self.read = self.end - staged.len();
            if written == samples.len() || !self.refill() {
                break;
            }
        }
        self.pair = [left, right];
        self.phase = phase;
        written
    }

    fn read_block(&mut self, samples: &mut [f64]) {
        let count = if !self.ready {
            0
        } else if self.mic {
            self.read_clocked(samples)
        } else {
            self.read_direct(samples)
        };
        let (valid, missing) = samples.split_at_mut(count);
        for sample in &mut *valid {
            if self.fade == 1.0 {
                break;
            }
            self.fade = (self.fade + self.fade_step).min(1.0);
            *sample = self.fade_from + self.fade * (*sample - self.fade_from);
        }
        if let Some(&sample) = valid.last() {
            self.last = sample;
        }
        if !missing.is_empty() {
            if self.ready {
                self.buffer_underflows += 1;
            }
            self.ready = false;
            for sample in missing {
                self.last *= 1.0 - self.fade_step;
                if self.last.abs() < 1e-12 {
                    self.last = 0.0;
                }
                *sample = self.last;
            }
        }
    }

    #[cfg(test)]
    fn next(&mut self) -> f64 {
        let mut sample = [0.0];
        self.read_block(&mut sample);
        sample[0]
    }
}

struct BlockSender {
    resampler: MonoResampler,
    output: Vec<f32>,
}

impl BlockSender {
    fn new(source_rate: u32, playback_rate: u32) -> wav::Result<Self> {
        Ok(Self {
            resampler: MonoResampler::new(source_rate, playback_rate)
                .ok_or("vocoder source and output rates must be 8–384 kHz")?,
            output: Vec::with_capacity(CHUNK * playback_rate.div_ceil(source_rate) as usize),
        })
    }

    fn send(&mut self, producer: &mut Producer<f32>, input: &[f32], wait: bool) -> bool {
        self.output.clear();
        self.resampler.process(input, &mut self.output);
        let mut remaining = self.output.as_slice();
        while !remaining.is_empty() {
            remaining = producer.push_partial_slice(remaining).1;
            if !remaining.is_empty() {
                if !wait || producer.is_abandoned() {
                    return false;
                }
                thread::sleep(Duration::from_millis(1));
            }
        }
        true
    }
}

fn stream_wav(
    mut reader: wav::Reader,
    sender: &mut BlockSender,
    producer: &mut Producer<f32>,
) -> wav::Result<()> {
    let mut block = [0.0; CHUNK];
    while !producer.is_abandoned() {
        let mut filled = 0;
        for frame in wav::frames(&mut reader) {
            let [left, right] = frame?;
            block[filled] = (0.5 * (left + right)).clamp(-16.0, 16.0) as f32;
            filled += 1;
            if filled == CHUNK {
                if !sender.send(producer, &block, true) {
                    return Ok(());
                }
                filled = 0;
            }
        }
        if !sender.send(producer, &block[..filled], true) {
            return Ok(());
        }
        reader.seek(0)?;
    }
    Ok(())
}

fn open_microphone(device: &str, rate: u32) -> Result<(PCM, Format, usize, usize), alsa::Error> {
    let pcm = PCM::new(device, Direction::Capture, true)?;
    let (format, channels, chunk) = {
        let params = HwParams::any(&pcm)?;
        params.set_access(Access::RWInterleaved)?;
        params.set_rate_resample(false)?;
        params.set_rate(rate, ValueOr::Nearest)?;
        let format = if params.set_format(Format::s32()).is_ok() {
            Format::s32()
        } else {
            params.set_format(Format::s16())?;
            Format::s16()
        };
        let channels = if params.set_channels(1).is_ok() {
            1
        } else {
            params.set_channels(2)?;
            2
        };
        let period = params.set_period_size_near(rate.div_ceil(400) as _, ValueOr::Nearest)?;
        params.set_buffer_size_near(period * 4)?;
        pcm.hw_params(&params)?;
        let current = pcm.hw_params_current()?;
        if current.get_rate()? != rate {
            return Err(alsa::Error::new("vocoder capture rate", libc::EINVAL));
        }
        let chunk = (current.get_period_size()? as usize).clamp(1, CHUNK);
        (format, channels, chunk)
    };
    let software = pcm.sw_params_current()?;
    software.set_avail_min(chunk as _)?;
    pcm.sw_params(&software)?;
    drop(software);
    pcm.start()?;
    Ok((pcm, format, channels, chunk))
}

fn stream_microphone(
    device: &str,
    rate: u32,
    sender: &mut BlockSender,
    producer: &mut Producer<f32>,
    health: &CaptureHealth,
) {
    let mut reported = false;
    while !producer.is_abandoned() {
        let result = open_microphone(device, rate).and_then(|(pcm, format, channels, chunk)| {
            if reported {
                eprintln!("Vocoder microphone {device} reconnected");
            }
            reported = false;
            let mut capture = Capture {
                pcm: &pcm,
                channels,
                chunk,
                sender,
                producer,
                health,
            };
            if format == Format::s32() {
                capture.read(pcm.io_i32()?, |sample| {
                    (f64::from(sample) / 2_147_483_648.0) as f32
                })
            } else {
                capture.read(pcm.io_i16()?, |sample| f32::from(sample) / 32_768.0)
            }
        });
        match result {
            Ok(()) => break,
            Err(error) => {
                if !reported {
                    eprintln!("Waiting for vocoder microphone {device} at {rate} Hz: {error}");
                }
                reported = true;
                health.epoch.fetch_add(1, Ordering::Release);
                sender.resampler.reset();
                thread::sleep(Duration::from_millis(250));
            }
        }
    }
}

struct Capture<'a> {
    pcm: &'a PCM,
    channels: usize,
    chunk: usize,
    sender: &'a mut BlockSender,
    producer: &'a mut Producer<f32>,
    health: &'a CaptureHealth,
}

impl Capture<'_> {
    fn read<T: IoFormat + Default>(
        &mut self,
        io: IO<'_, T>,
        normalize: impl Fn(T) -> f32,
    ) -> Result<(), alsa::Error> {
        let mut samples = [T::default(); CHUNK * 2];
        let mut mono = [0.0; CHUNK];
        while !self.producer.is_abandoned() {
            let result = match io.readi(&mut samples[..self.chunk * self.channels]) {
                Ok(0) => self.pcm.wait(Some(20)).map(|_| 0),
                Err(error) if error.errno() == libc::EAGAIN => self.pcm.wait(Some(20)).map(|_| 0),
                result => result,
            };
            match result {
                Ok(0) => continue,
                Ok(count) => {
                    for (frame, output) in samples[..count * self.channels]
                        .chunks_exact(self.channels)
                        .zip(&mut mono)
                    {
                        *output = normalize(frame[0]);
                    }
                    if !self.sender.send(self.producer, &mono[..count], false) {
                        self.health.queue_overruns.fetch_add(1, Ordering::Relaxed);
                        self.health.epoch.fetch_add(1, Ordering::Release);
                        thread::sleep(Duration::from_micros(500));
                    }
                }
                Err(error) if error.errno() == libc::EINTR => continue,
                Err(error) if error.errno() == libc::EPIPE => {
                    self.health.xruns.fetch_add(1, Ordering::Relaxed);
                    self.health.epoch.fetch_add(1, Ordering::Release);
                    self.sender.resampler.reset();
                    self.pcm.prepare()?;
                    self.pcm.start()?;
                }
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::render_profile::{
        self, Elapsed, GuestScheduler, Mode, SpanLog, Stage, Stamp, WallTimes,
        cpu_ns as thread_cpu_ns,
    };
    use super::super::{Renderer, Route, SoundOptions, VOCODER_MIX_CC};
    use super::*;
    use raspberry_pi_synth::{
        instruments::InstrumentKind, midi::Message, preset::Patch, ump::RouteAddress,
    };
    use std::{f64::consts::TAU, time::Instant};

    #[test]
    fn microphone_clock_drift_and_discontinuities_stay_bounded() {
        for drift in [-0.0012, 0.0012] {
            let (mut producer, mut input) = BufferedInput::channel(48_000, true);
            producer.push_entire_slice(&[0.25; 384]).unwrap();
            let mut fractional = 0.0;
            for _ in 0..2_500 {
                input.begin_block(128);
                for _ in 0..128 {
                    assert!(input.next().is_finite());
                }
                assert!(input.ready);
                fractional += 128.0 * (1.0 + drift);
                let count = fractional as usize;
                fractional -= count as f64;
                producer.push_entire_slice(&[0.25; 129][..count]).unwrap();
            }
            assert!(
                (input.step - (1.0 + drift)).abs() < 0.00035,
                "{}",
                input.step
            );
            assert!(input.available() < 550);
            let before_gap = input.last;
            input.capture_health.epoch.fetch_add(1, Ordering::Release);
            input.begin_block(128);
            assert_eq!(input.available(), 0);
            assert!(!input.ready);
            let after_gap = input.next();
            assert!(after_gap < before_gap && before_gap - after_gap < 0.01);
            producer.push_entire_slice(&[0.2; 384]).unwrap();
            input.begin_block(128);
            assert!(input.ready);
            assert!((input.next() - after_gap).abs() < 0.01);
            for _ in 0..128 {
                input.next();
            }
            assert!((input.last - 0.2).abs() < 1e-7);
        }
    }

    #[test]
    fn batch_reads_keep_fifo_order_when_trimming_staged_and_queued_samples() {
        let (mut producer, mut input) = BufferedInput::channel(384_000, true);
        let source: [f32; READ_BATCH * 3] = std::array::from_fn(|index| index as f32);
        producer.push_entire_slice(&source).unwrap();
        assert_eq!(input.pop(), Some(0.0));
        assert_eq!(input.consumer.slots(), source.len() - READ_BATCH);
        assert_eq!(input.available(), source.len() - 1);

        input.trim(2);
        assert_eq!(input.pop(), Some(3.0));
        input.trim(READ_BATCH);
        for &sample in &source[READ_BATCH + 4..] {
            assert_eq!(input.pop(), Some(f64::from(sample)));
        }
        assert_eq!(input.available(), 0);
        assert_eq!(input.pop(), None);
    }

    #[test]
    fn clocked_blocks_keep_phase_and_fade_across_refills_and_midi_boundaries() {
        for step in [0.997, 1.0, 1.003] {
            let (mut first_producer, mut whole) = BufferedInput::channel(384_000, true);
            let (mut second_producer, mut split) = BufferedInput::channel(384_000, true);
            let source: Vec<_> = (0..whole.target)
                .map(|n| (f64::from(n as u32) * 0.17).sin() as f32)
                .collect();
            first_producer.push_entire_slice(&source).unwrap();
            second_producer.push_entire_slice(&source).unwrap();
            whole.begin_block(512);
            split.begin_block(512);
            whole.step = step;
            split.step = step;
            // Run past the end to exercise the starvation fade as well.
            let mut expected = vec![0.0; source.len() + 512];
            let mut actual = expected.clone();
            whole.read_block(&mut expected);
            for slice in actual.chunks_mut(63) {
                split.read_block(slice);
            }
            assert_eq!(actual, expected);
            assert_eq!(split.phase, whole.phase);
            assert_eq!(split.buffer_underflows, 1);
            assert_eq!(whole.buffer_underflows, 1);
        }
    }

    #[test]
    fn queue_status_counts_each_starvation_once_after_prefill() {
        let (mut producer, mut input) = BufferedInput::channel(48_000, false);
        input.begin_block(512);
        assert_eq!(input.next(), 0.0);
        assert_eq!(input.status().buffer_underflows, 0);

        let data = vec![0.25; input.target];
        producer.push_entire_slice(&data).unwrap();
        input.begin_block(512);
        assert!(input.status().ready);
        input.next();
        assert_eq!(input.status().buffered_frames, data.len() - 1);
        for _ in 0..data.len() + 32 {
            input.next();
        }
        let status = input.status();
        assert_eq!(status.source, "wav");
        assert_eq!(status.buffer_underflows, 1);
        assert_eq!(status.buffered_frames, 0);
        assert!(!status.ready);
        assert!(status.capture_xruns.is_none());
        assert!(status.capture_queue_overruns.is_none());
    }

    #[test]
    fn short_wav_is_looped_and_resampled_by_the_live_worker() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("voice.wav");
        let mut file = hound::WavWriter::create(
            &path,
            hound::WavSpec {
                channels: 1,
                sample_rate: 48_000,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )
        .unwrap();
        for n in 0..480 {
            file.write_sample((16_000.0 * (TAU * 400.0 * f64::from(n) / 48_000.0).sin()) as i16)
                .unwrap();
        }
        file.finalize().unwrap();
        let mut live = LiveVocoder::start(
            Source::Wav(&path),
            48_000,
            384_000,
            VocoderSettings::default(),
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        while live.input.consumer.slots() < live.input.target && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(1));
        }
        live.begin_block(512);
        assert!(live.input.ready);
        let mut output = std::array::from_fn::<_, 512, _>(|i| {
            let value = (TAU * 400.0 * i as f64 / 384_000.0).sin() as f32 * 0.25;
            [value; 2]
        });
        live.process(&mut output);
        assert!(output.iter().any(|frame| frame[0].abs() > 1e-6));
    }

    #[test]
    fn virtual_alsa_microphone_opens_at_its_own_rate() {
        let (pcm, format, channels, chunk) = open_microphone("null", 48_000).unwrap();
        assert_eq!(pcm.hw_params_current().unwrap().get_rate().unwrap(), 48_000);
        assert_eq!(channels, 1);
        assert_eq!(format, Format::s32());
        assert!(
            pcm.io_i32()
                .unwrap()
                .readi(&mut [0; CHUNK][..chunk])
                .unwrap()
                > 0
        );
    }

    #[test]
    fn vocoder_keeps_sample_position_and_midi_delivery_at_384_khz() {
        const RATE: u32 = 384_000;
        const BLOCK: usize = 512;
        let route = Route::new(
            RouteAddress::DEFAULT,
            RATE,
            Patch::default(),
            SoundOptions {
                instrument: InstrumentKind::Analog,
                ..SoundOptions::default()
            },
        )
        .unwrap();
        let (mut renderer, mut midi) = Renderer::from_routes(RATE, vec![route]);
        let (mut producer, input) = BufferedInput::channel(RATE, false);
        let vocoder = Vocoder::new(
            RATE,
            VocoderSettings {
                unvoiced_mix: 0.0,
                ..Default::default()
            },
        )
        .unwrap();
        renderer.routes[0].output.vocoder = Some(LiveVocoder {
            effect: vocoder,
            input,
        });
        let mut source = 0;
        let mut send_voice = |count: usize| {
            for n in source..source + count {
                let sample = (TAU * 440.0 * n as f64 / f64::from(RATE)).sin() as f32 * 0.7;
                producer.push(sample).unwrap();
            }
            source += count;
        };
        send_voice(RATE as usize * 24 / 1000);
        let now = Instant::now();
        let time = |frame| now + Duration::from_secs_f64(frame as f64 / f64::from(RATE));
        let mut mono = [0.0; BLOCK];
        let mut scratch = [[0.0; 2]; BLOCK];
        let mut output = [[0.0; 2]; BLOCK];
        renderer.render_stereo(now, &mut mono, &mut scratch, &mut output);
        assert!(output.iter().all(|&frame| frame == [0.0; 2]));
        send_voice(BLOCK);
        for note in 66..74 {
            midi.send_routed(
                time(BLOCK + 97),
                0,
                Message::NoteOn {
                    note,
                    velocity: 110,
                },
            );
        }
        renderer.render_stereo(time(BLOCK), &mut mono, &mut scratch, &mut output);
        assert!(output[..=97].iter().all(|&frame| frame == [0.0; 2]));
        let onset = output
            .iter()
            .position(|frame| frame[0].abs() > 1e-6)
            .unwrap();
        assert!(onset - 97 < 192);
        assert_eq!(renderer.routes[0].active_voice_count(), 8);

        let mut times = [Duration::ZERO; 128];
        for (index, elapsed) in (2..).zip(&mut times) {
            send_voice(BLOCK);
            for offset in (0..BLOCK).step_by(64) {
                midi.send_routed(
                    time(index * BLOCK + offset),
                    0,
                    Message::ControlChange {
                        number: VOCODER_MIX_CC,
                        value: ((index * 7 + offset) & 127) as u8,
                    },
                );
            }
            let start = Instant::now();
            renderer.render_stereo(time(index * BLOCK), &mut mono, &mut scratch, &mut output);
            *elapsed = start.elapsed();
            assert!(output.iter().flatten().all(|sample| sample.is_finite()));
            assert_eq!(renderer.routes[0].active_voice_count(), 8);
        }
        assert_eq!(renderer.recovery_discards, 0);
        assert_eq!(renderer.pcm_restart_discards, 0);
        assert!(renderer.queue.is_empty());
        assert!(renderer.pending.is_none());
        let period = time(BLOCK) - now;
        let total: Duration = times.iter().sum();
        let overruns = times.iter().filter(|&&elapsed| elapsed > period).count();
        times.sort_unstable();
        let p95 = times[(times.len() * 95).div_ceil(100) - 1];
        println!(
            "384 kHz / {BLOCK} frames / 8 analog notes + CC: mean {:?}, p95 {p95:?}, worst {:?}, {overruns}/{} over {period:?}, onset {} frames after MIDI",
            total / times.len() as u32,
            times[times.len() - 1],
            times.len(),
            onset - 97
        );
    }

    #[test]
    #[ignore = "wall-clock profile; run by itself in a release build"]
    fn profile_vocoder_384_khz() {
        for (label, drift) in [
            ("synth", None),
            ("synth + vocoder (FIFO only)", Some(0.0)),
            ("synth + vocoder (mic +1200 ppm)", Some(0.0012)),
            ("synth + vocoder (mic -1200 ppm)", Some(-0.0012)),
        ] {
            profile_case::<PROFILE_PERIOD>(label, drift);
        }
    }

    #[test]
    #[ignore = "PCM period comparison; run by itself in a release build"]
    fn profile_vocoder_mic_periods() {
        profile_case::<512>("mic +1200 ppm at 512 frames", Some(0.0012));
        profile_case::<1024>("mic +1200 ppm at 1024 frames", Some(0.0012));
        profile_case::<2048>("mic +1200 ppm at 2048 frames", Some(0.0012));
    }

    #[test]
    #[ignore = "1024-frame render stages; run by itself in a release build"]
    fn profile_vocoder_stages_384_khz() {
        measure_case::<1024>("1024 frames, whole render", Some(0.0012), Mode::Off, true);
        measure_case::<1024>(
            "1024 frames, stage timing",
            Some(0.0012),
            Mode::Detailed,
            true,
        );
    }

    #[test]
    #[ignore = "low-overhead wall stage timing; run by itself in a release build"]
    fn profile_vocoder_wall_384_khz() {
        measure_case::<1024>("1024 frames, wall stages", Some(0.0012), Mode::Wall, true);
    }

    #[test]
    #[ignore = "counterbalanced profiler overhead; run by itself in a release build"]
    fn profile_vocoder_instrumentation_384_khz() {
        use Mode::{Detailed, Off, Wall};
        let orders = [
            [Off, Wall, Detailed],
            [Wall, Detailed, Off],
            [Detailed, Off, Wall],
            [Detailed, Wall, Off],
            [Off, Detailed, Wall],
            [Wall, Off, Detailed],
        ];
        for (index, order) in orders.into_iter().enumerate() {
            println!("instrumentation round {}", index + 1);
            for mode in order {
                let label = match mode {
                    Off => "off",
                    Wall => "wall",
                    Detailed => "detailed",
                };
                measure_case::<1024>(&format!("render {label}"), Some(0.0012), mode, true);
                measure_fixed_instrumentation(label, mode);
            }
        }
    }

    fn measure_fixed_instrumentation(label: &str, mode: Mode) {
        const SPANS: usize = 16;
        const WARMUP: usize = PROFILE_WARMUP / 2;
        const BLOCKS: usize = PROFILE_BLOCKS / 2;
        let period = profile_period(1024);
        let scheduler = std::fs::File::open("/proc/thread-self/schedstat").ok();
        let mut cpu = Vec::with_capacity(BLOCKS);
        let mut wall = Vec::with_capacity(BLOCKS);
        let mut outliers = Vec::new();
        for index in 0..WARMUP + BLOCKS {
            let scheduler_start = scheduler.as_ref().and_then(GuestScheduler::read);
            render_profile::start(mode);
            let start = Stamp::now();
            drop(render_profile::span(Stage::Vocoder));
            {
                let _midi = render_profile::span(Stage::Midi);
                for slot in 0..SPANS {
                    let _route = render_profile::span(Stage::Route);
                    let seed = (index * SPANS + slot) as u32 + 1;
                    {
                        let _instrument = render_profile::span_frames(Stage::Instrument, 64);
                        std::hint::black_box(fixed_integers(seed, 8_192));
                    }
                    {
                        let _vocoder = render_profile::span_frames(Stage::Vocoder, 64);
                        std::hint::black_box(fixed_integers(seed, 2_048));
                    }
                }
            }
            let elapsed = start.elapsed();
            match mode {
                Mode::Off => (),
                Mode::Wall => {
                    std::hint::black_box(render_profile::finish_wall());
                }
                Mode::Detailed => {
                    std::hint::black_box(render_profile::finish());
                }
            }
            if index >= WARMUP {
                let elapsed_wall = Duration::from_nanos(elapsed.wall_ns);
                cpu.push(Duration::from_nanos(elapsed.cpu_ns));
                wall.push(elapsed_wall);
                if elapsed_wall >= Duration::from_millis(1) {
                    let guest_scheduler = scheduler_start
                        .zip(scheduler.as_ref().and_then(GuestScheduler::read))
                        .map(|(before, after)| after.delta_since(before));
                    outliers.push((index - WARMUP, elapsed, guest_scheduler));
                }
            }
        }
        println!("fixed {label}: {BLOCKS} blocks");
        print_times("CPU", &mut cpu, period);
        print_times("wall", &mut wall, period);
        for (block, elapsed, guest_scheduler) in outliers {
            println!(
                "fixed_instrumentation_outlier {}",
                serde_json::json!({
                    "block": block, "period_ns": period.as_nanos() as u64,
                    "elapsed": elapsed, "guest_scheduler": guest_scheduler,
                })
            );
        }
    }

    #[test]
    #[ignore = "matched fixed-work spans; run by itself in a release build"]
    fn profile_vocoder_fixed_spans_384_khz() {
        const SPANS: usize = 16;
        const BLOCKS: usize = PROFILE_BLOCKS / 2;
        const WARMUP: usize = PROFILE_WARMUP / 2;
        const SLOW_SPAN_NS: u64 = 1_000_000;
        let period = profile_period(1024);
        let scheduler = std::fs::File::open("/proc/thread-self/schedstat").ok();
        let mut span_cpu = Vec::with_capacity(BLOCKS * SPANS);
        let mut span_wall = Vec::with_capacity(BLOCKS * SPANS);
        let mut block_cpu = Vec::with_capacity(BLOCKS);
        let mut block_wall = Vec::with_capacity(BLOCKS);
        let mut outliers = Vec::new();
        for index in 0..WARMUP + BLOCKS {
            let scheduler_start = scheduler.as_ref().and_then(GuestScheduler::read);
            let start = Stamp::now();
            let spans: [Elapsed; SPANS] =
                std::array::from_fn(|slot| measure_fixed_work((index * SPANS + slot) as u32 + 1));
            let elapsed = start.elapsed();
            if index < WARMUP {
                continue;
            }
            let longest = spans.iter().max_by_key(|span| span.wall_ns).unwrap();
            if longest.wall_ns >= SLOW_SPAN_NS || elapsed.wall_ns > period.as_nanos() as u64 {
                let guest_scheduler = scheduler_start
                    .zip(scheduler.as_ref().and_then(GuestScheduler::read))
                    .map(|(before, after)| after.delta_since(before));
                outliers.push((index - WARMUP, elapsed, guest_scheduler, spans));
            }
            block_cpu.push(Duration::from_nanos(elapsed.cpu_ns));
            block_wall.push(Duration::from_nanos(elapsed.wall_ns));
            for span in spans {
                span_cpu.push(Duration::from_nanos(span.cpu_ns));
                span_wall.push(Duration::from_nanos(span.wall_ns));
            }
        }
        println!("fixed-work control: {BLOCKS} blocks, {SPANS} identical workloads per block");
        print_times("fixed span CPU", &mut span_cpu, period);
        print_times("fixed span wall", &mut span_wall, period);
        print_times("fixed block CPU", &mut block_cpu, period);
        print_times("fixed block wall", &mut block_wall, period);
        for (block, elapsed, guest_scheduler, spans) in outliers {
            println!(
                "fixed_span_outlier {}",
                serde_json::json!({
                    "block": block, "period_ns": period.as_nanos() as u64,
                    "elapsed": elapsed, "guest_scheduler": guest_scheduler, "spans": spans,
                })
            );
        }
    }

    fn measure_fixed_work(seed: u32) -> Elapsed {
        let start = Stamp::now();
        std::hint::black_box(fixed_integers(seed, 8_192));
        start.elapsed()
    }

    fn fixed_integers(seed: u32, iterations: usize) -> u32 {
        let mut number = std::hint::black_box(seed);
        for _ in 0..iterations {
            number ^= number << 13;
            number ^= number >> 17;
            number ^= number << 5;
        }
        number
    }

    const PROFILE_RATE: u32 = 384_000;
    const PROFILE_PERIOD: usize = 512;
    const PROFILE_WARMUP: usize = 256;
    const PROFILE_BLOCKS: usize = 2_048;

    struct SimulatedCapture {
        waveform: [f32; 9_600],
        sent: usize,
        due: f64,
        drift: f64,
    }

    impl SimulatedCapture {
        fn new(drift: f64) -> Self {
            Self {
                waveform: std::array::from_fn(|n| {
                    let t = n as f64 / f64::from(PROFILE_RATE);
                    (0.48 * (TAU * 440.0 * t).sin() + 0.18 * (TAU * 5_000.0 * t).sin()) as f32
                }),
                sent: 0,
                due: 0.0,
                drift,
            }
        }

        fn feed(&mut self, producer: &mut Producer<f32>, frames: usize) {
            // A 2.5 ms capture period at 48 kHz delivers 960 resampled frames.
            self.due += frames as f64 * (1.0 + self.drift);
            while self.due >= 960.0 {
                self.due -= 960.0;
                producer
                    .push_entire_slice(&self.waveform[self.sent..self.sent + 960])
                    .unwrap();
                self.sent = (self.sent + 960) % self.waveform.len();
            }
        }
    }

    #[test]
    #[ignore = "isolated input profile; run by itself in a release build"]
    fn profile_vocoder_input_384_khz() {
        for (label, drift) in [
            ("input slice (no FIFO)", None),
            ("input FIFO only", Some(0.0)),
            ("input FIFO + mic correction +1200 ppm", Some(0.0012)),
            ("input FIFO + mic correction -1200 ppm", Some(-0.0012)),
        ] {
            let mut source = SimulatedCapture::new(drift.unwrap_or(0.0));
            let mut path = drift.map(|drift| {
                let (mut producer, input) = BufferedInput::channel(PROFILE_RATE, drift != 0.0);
                producer
                    .push_entire_slice(&vec![0.0; input.target + 960])
                    .unwrap();
                (producer, input)
            });
            let mut samples = [0.0; PROFILE_PERIOD];
            let mut cpu = Vec::with_capacity(PROFILE_BLOCKS);
            for index in 0..PROFILE_WARMUP + PROFILE_BLOCKS {
                if let Some((producer, _)) = &mut path {
                    source.feed(producer, PROFILE_PERIOD);
                }
                let start = thread_cpu_ns();
                if let Some((_, input)) = &mut path {
                    input.begin_block(PROFILE_PERIOD);
                    for slice in samples.chunks_mut(64) {
                        input.read_block(slice);
                    }
                } else {
                    let start = (index % 10) * PROFILE_PERIOD;
                    let source =
                        std::hint::black_box(&source.waveform[start..start + PROFILE_PERIOD]);
                    for (out, &sample) in samples.iter_mut().zip(source) {
                        *out = f64::from(sample);
                    }
                }
                std::hint::black_box(&samples);
                let elapsed = Duration::from_nanos(thread_cpu_ns() - start);
                if index >= PROFILE_WARMUP {
                    cpu.push(elapsed);
                }
            }
            if let Some((_, input)) = &path {
                assert_eq!(input.status().buffer_underflows, 0);
            }
            print_times(label, &mut cpu, profile_period(PROFILE_PERIOD));
        }
    }

    fn thread_usage() -> (i64, i64) {
        let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
        // The kernel initializes the usage counters on success.
        assert_eq!(
            unsafe { libc::getrusage(libc::RUSAGE_THREAD, usage.as_mut_ptr()) },
            0
        );
        let usage = unsafe { usage.assume_init() };
        (
            usage.ru_nvcsw + usage.ru_nivcsw,
            usage.ru_minflt + usage.ru_majflt,
        )
    }

    fn profile_period(frames: usize) -> Duration {
        Duration::from_secs_f64(frames as f64 / f64::from(PROFILE_RATE))
    }

    fn print_times(metric: &str, values: &mut [Duration], period: Duration) {
        values.sort_unstable();
        let total: Duration = values.iter().sum();
        let misses = values.iter().filter(|&&value| value > period).count();
        println!(
            "  {metric}: mean {:?}, p50 {:?}, p95 {:?}, max {:?}, misses {misses}",
            total / values.len() as u32,
            values[values.len().div_ceil(2) - 1],
            values[(values.len() * 95).div_ceil(100) - 1],
            values[values.len() - 1],
        );
    }

    fn profile_case<const BLOCK: usize>(label: &str, drift: Option<f64>) {
        measure_case::<BLOCK>(label, drift, Mode::Off, false);
    }

    #[derive(serde::Serialize)]
    struct DeadlineMiss {
        block: usize,
        start_frame: usize,
        period_ns: u64,
        render: Elapsed,
        fixed_work: Elapsed,
        fixed_work_after: Elapsed,
        context_switches: i64,
        page_faults: i64,
        #[serde(skip_serializing_if = "Option::is_none")]
        guest_scheduler: Option<GuestScheduler>,
        #[serde(skip_serializing_if = "Option::is_none")]
        stages: Option<DeadlineStages>,
        #[serde(skip_serializing_if = "Option::is_none")]
        wall_stages: Option<WallTimes>,
    }

    #[derive(serde::Serialize)]
    struct DeadlineStages {
        midi_enqueue: Elapsed,
        midi_dispatch: Elapsed,
        instrument: Elapsed,
        vocoder: Elapsed,
        other_render: Elapsed,
        longest_instrument_span: Elapsed,
        longest_vocoder_span: Elapsed,
        instrument_spans: SpanLog,
        vocoder_spans: SpanLog,
    }

    fn measure_case<const BLOCK: usize>(
        label: &str,
        drift: Option<f64>,
        mode: Mode,
        control: bool,
    ) {
        const RATE: u32 = PROFILE_RATE;
        let stages = mode == Mode::Detailed;
        let warmup = PROFILE_WARMUP * PROFILE_PERIOD / BLOCK;
        let blocks = PROFILE_BLOCKS * PROFILE_PERIOD / BLOCK;
        let (mut renderer, mut midi) = Renderer::from_routes(
            RATE,
            vec![
                Route::new(
                    RouteAddress::DEFAULT,
                    RATE,
                    Patch::default(),
                    SoundOptions {
                        instrument: InstrumentKind::Analog,
                        ..SoundOptions::default()
                    },
                )
                .unwrap(),
            ],
        );
        let mut capture = drift.map(|drift| {
            let (mut producer, input) = BufferedInput::channel(RATE, drift != 0.0);
            producer
                .push_entire_slice(&vec![0.0; input.target + 960])
                .unwrap();
            renderer.routes[0].output.vocoder = Some(LiveVocoder {
                effect: Vocoder::new(RATE, VocoderSettings::default()).unwrap(),
                input,
            });
            (SimulatedCapture::new(drift), producer)
        });
        let now = Instant::now();
        let time = |frame| now + Duration::from_secs_f64(frame as f64 / f64::from(RATE));
        for note in 66..74 {
            midi.send_routed(
                time(97),
                0,
                Message::NoteOn {
                    note,
                    velocity: 110,
                },
            );
        }
        let mut mono = [0.0; BLOCK];
        let mut scratch = [[0.0; 2]; BLOCK];
        let mut output = [[0.0; 2]; BLOCK];
        let mut cpu = Vec::with_capacity(blocks);
        let mut wall = Vec::with_capacity(blocks);
        let period = profile_period(BLOCK);
        let mut wall_only_misses = 0;
        let mut switched_misses = 0;
        let mut faulted_misses = 0;
        let mut stage_samples: [Vec<Duration>; 4] = std::array::from_fn(|_| Vec::new());
        let mut stage_misses: [Vec<Duration>; 4] = std::array::from_fn(|_| Vec::new());
        let mut control_cpu = Vec::new();
        let mut control_wall = Vec::new();
        let mut deadline_misses = Vec::with_capacity(if control { blocks } else { 0 });
        let scheduler_file = if control {
            std::fs::File::open("/proc/thread-self/schedstat").ok()
        } else {
            None
        };
        for index in 0..warmup + blocks {
            if let Some((source, producer)) = &mut capture {
                source.feed(producer, BLOCK);
            }
            let enqueue_start = stages.then(Stamp::now);
            for (event, offset) in (0..BLOCK).step_by(64).enumerate() {
                midi.send_routed(
                    time(index * BLOCK + offset),
                    0,
                    Message::ControlChange {
                        number: if event % 2 == 0 { 74 } else { VOCODER_MIX_CC },
                        value: ((index * 7 + event * 17) & 127) as u8,
                    },
                );
            }
            let enqueue = enqueue_start.map(Stamp::elapsed).unwrap_or_default();
            let fixed_work = if control {
                let elapsed = measure_fixed_work(index as u32 + 1);
                if index >= warmup {
                    control_cpu.push(Duration::from_nanos(elapsed.cpu_ns));
                    control_wall.push(Duration::from_nanos(elapsed.wall_ns));
                }
                elapsed
            } else {
                Elapsed::default()
            };
            render_profile::start(mode);
            let (switches, faults) = thread_usage();
            let scheduler_start = scheduler_file.as_ref().and_then(GuestScheduler::read);
            let start = Stamp::now();
            renderer.render_stereo(time(index * BLOCK), &mut mono, &mut scratch, &mut output);
            let render = start.elapsed();
            let cpu_time = Duration::from_nanos(render.cpu_ns);
            let wall_time = Duration::from_nanos(render.wall_ns);
            let missed = wall_time > period;
            let times = stages.then(render_profile::finish);
            let wall_times = (mode == Mode::Wall).then(render_profile::finish_wall);
            if index >= warmup && missed {
                let guest_scheduler = scheduler_start
                    .zip(scheduler_file.as_ref().and_then(GuestScheduler::read))
                    .map(|(before, after)| after.delta_since(before));
                let (current_switches, current_faults) = thread_usage();
                switched_misses += usize::from(current_switches > switches);
                faulted_misses += usize::from(current_faults > faults);
                if control {
                    let fixed_work_after = measure_fixed_work(index as u32 + 1);
                    deadline_misses.push(DeadlineMiss {
                        block: index - warmup,
                        start_frame: index * BLOCK,
                        period_ns: period.as_nanos() as u64,
                        render,
                        fixed_work,
                        fixed_work_after,
                        context_switches: current_switches - switches,
                        page_faults: current_faults - faults,
                        guest_scheduler,
                        stages: times.as_ref().map(|times| DeadlineStages {
                            midi_enqueue: enqueue,
                            midi_dispatch: times.midi,
                            instrument: times.instrument,
                            vocoder: times.vocoder,
                            other_render: render
                                .saturating_sub(times.midi)
                                .saturating_sub(times.instrument)
                                .saturating_sub(times.vocoder),
                            longest_instrument_span: times.longest_instrument_span,
                            longest_vocoder_span: times.longest_vocoder_span,
                            instrument_spans: times.instrument_spans.clone(),
                            vocoder_spans: times.vocoder_spans.clone(),
                        }),
                        wall_stages: wall_times,
                    });
                }
            }
            if let Some(times) = times {
                if index >= warmup {
                    for (slot, elapsed) in [enqueue, times.midi, times.instrument, times.vocoder]
                        .into_iter()
                        .enumerate()
                    {
                        let elapsed = Duration::from_nanos(elapsed.cpu_ns);
                        stage_samples[slot].push(elapsed);
                        if missed {
                            stage_misses[slot].push(elapsed);
                        }
                    }
                }
            }
            if index >= warmup {
                cpu.push(cpu_time);
                wall.push(wall_time);
                wall_only_misses += usize::from(missed && cpu_time <= period);
            }
            assert!(output.iter().flatten().all(|sample| sample.is_finite()));
            assert_eq!(renderer.routes[0].active_voice_count(), 8);
        }
        assert_eq!(renderer.ingress.rejected.load(Ordering::Relaxed), 0);
        assert_eq!(renderer.recovery_discards, 0);
        assert_eq!(renderer.pcm_restart_discards, 0);
        assert!(renderer.queue.is_empty());
        assert!(renderer.pending.is_none());
        if let Some(vocoder) = &renderer.routes[0].output.vocoder {
            assert_eq!(vocoder.status().buffer_underflows, 0);
        }
        println!(
            "{label}: {blocks} blocks, {period:?} per block, {wall_only_misses} wall-only misses, {switched_misses} misses with context switches, {faulted_misses} with page faults"
        );
        for (metric, values) in [("CPU", &mut cpu), ("wall", &mut wall)] {
            print_times(metric, values, period);
        }
        if control {
            print_times("fixed work CPU", &mut control_cpu, period);
            print_times("fixed work wall", &mut control_wall, period);
            for record in deadline_misses {
                println!("deadline_miss {}", serde_json::to_string(&record).unwrap());
            }
        }
        if stages {
            for (slot, metric) in ["MIDI enqueue", "MIDI dispatch", "instrument", "Vophex"]
                .into_iter()
                .enumerate()
            {
                print_times(metric, &mut stage_samples[slot], period);
                if !stage_misses[slot].is_empty() {
                    print_times(
                        &format!("{metric} on misses"),
                        &mut stage_misses[slot],
                        period,
                    );
                }
            }
        }
    }
}
