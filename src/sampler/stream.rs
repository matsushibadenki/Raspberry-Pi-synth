//! Forward PCM WAV streaming. The render thread owns ready pages and transfers
//! their storage to one disk reader per route through bounded SPSC queues.
use super::{Clip, VOICES, invalid};
use hound::{SampleFormat, WavReader, WavSpec};
use rtrb::{Consumer, Producer, PushError, RingBuffer};
use std::{
    fs::File,
    io::{self, BufReader},
    path::{Path, PathBuf},
    sync::Arc,
    thread,
    time::Duration,
};

pub(super) const PAGE: usize = 4096;
const ATTACK: usize = 2 * PAGE;
const LOOKAHEAD: usize = 4;
const SLOTS: usize = VOICES * LOOKAHEAD;
type Reader = WavReader<BufReader<File>>;

pub(super) struct Source {
    path: PathBuf,
    spec: WavSpec,
    pub frames: usize,
    pub attack: Arc<Clip>,
}

impl Source {
    pub fn open(path: &Path) -> io::Result<Self> {
        let mut reader = WavReader::open(path).map_err(invalid)?;
        let spec = reader.spec();
        let frames = reader.duration() as usize;
        if !matches!(spec.channels, 1 | 2)
            || spec.sample_format != SampleFormat::Int
            || !matches!(spec.bits_per_sample, 8 | 16 | 24 | 32)
            || !(1..=384_000).contains(&spec.sample_rate)
            || frames == 0
        {
            return Err(invalid(
                "streaming requires a mono or stereo integer PCM WAV up to 384 kHz",
            ));
        }
        let mut prefix = vec![[0; 2]; frames.min(ATTACK + 1)];
        read_frames(&mut reader, &mut prefix)?;
        Ok(Self {
            path: path.to_owned(),
            spec,
            frames,
            attack: Arc::new(Clip::from_pcm32(spec.sample_rate, prefix)?),
        })
    }

    fn reader(&self) -> io::Result<Reader> {
        let reader = WavReader::open(&self.path).map_err(invalid)?;
        if reader.spec() != self.spec || reader.duration() as usize != self.frames {
            return Err(invalid("streamed WAV changed after bank preparation"));
        }
        Ok(reader)
    }
}

fn read_frames(reader: &mut Reader, buffer: &mut [[i32; 2]]) -> io::Result<()> {
    let spec = reader.spec();
    let shift = 32 - spec.bits_per_sample;
    let mut samples = reader.samples::<i32>();
    let mut next = || {
        samples
            .next()
            .ok_or_else(|| invalid("truncated streamed WAV"))?
            .map(|value| value << shift)
            .map_err(invalid)
    };
    for [left, right] in buffer {
        *left = next()?;
        *right = if spec.channels == 1 { *left } else { next()? };
    }
    Ok(())
}

struct Page {
    slot: usize,
    key: Option<(usize, usize)>,
    pcm: Box<[[i32; 2]]>,
    failed: bool,
}

pub(super) struct Stream {
    request: Producer<Page>,
    ready: Consumer<Page>,
    cache: Vec<Option<Page>>,
    offline: bool,
    pub failed: bool,
}

impl Stream {
    pub fn new(sources: Vec<Arc<Source>>) -> io::Result<Self> {
        let (request, mut jobs) = RingBuffer::<Page>::new(SLOTS);
        let (mut done, ready) = RingBuffer::new(SLOTS);
        let cache = (0..SLOTS)
            .map(|slot| {
                Some(Page {
                    slot,
                    key: None,
                    pcm: vec![[0; 2]; PAGE + 1].into_boxed_slice(),
                    failed: false,
                })
            })
            .collect();
        thread::Builder::new()
            .name("sampler-wav".into())
            .spawn(move || {
                let mut readers: [Option<(usize, Reader)>; VOICES] = std::array::from_fn(|_| None);
                let mut idle_us = 200;
                while !jobs.is_abandoned() {
                    let Ok(mut page) = jobs.pop() else {
                        thread::sleep(Duration::from_micros(idle_us));
                        idle_us = (idle_us * 2).min(4000);
                        continue;
                    };
                    idle_us = 200;
                    let (index, number) = page.key.expect("requested page");
                    let source = &sources[index];
                    let entry = &mut readers[page.slot / LOOKAHEAD];
                    let result = (|| -> io::Result<()> {
                        if entry.as_ref().is_none_or(|(id, _)| *id != index) {
                            *entry = Some((index, source.reader()?));
                        }
                        let reader = &mut entry.as_mut().unwrap().1;
                        let start = number * PAGE;
                        reader.seek(start as u32).map_err(invalid)?;
                        let len = (source.frames - start).min(PAGE + 1);
                        read_frames(reader, &mut page.pcm[..len])
                    })();
                    page.failed = result.is_err();
                    if done.push(page).is_err() {
                        break;
                    } // At most SLOTS pages exist.
                }
            })?;
        Ok(Self {
            request,
            ready,
            cache,
            offline: false,
            failed: false,
        })
    }

    pub fn set_offline(&mut self) {
        self.offline = true;
    }

    fn receive(&mut self) {
        while let Ok(page) = self.ready.pop() {
            let slot = page.slot;
            self.cache[slot] = Some(page);
        }
    }

    fn prefetch(&mut self, lane: usize, id: usize, first: usize, frames: usize) {
        let first = first.max(ATTACK / PAGE);
        for number in first..(first + LOOKAHEAD).min(frames.div_ceil(PAGE)) {
            let slot = lane * LOOKAHEAD + number % LOOKAHEAD;
            if let Some(page) = &self.cache[slot]
                && page.key == Some((id, number))
            {
                continue;
            }
            if let Some(mut page) = self.cache[slot].take() {
                page.key = Some((id, number));
                if let Err(PushError::Full(page)) = self.request.push(page) {
                    self.cache[slot] = Some(Page { key: None, ..page });
                }
            }
        }
    }

    pub fn page<'a>(
        &'a mut self,
        lane: usize,
        id: usize,
        number: usize,
        source: &'a Source,
    ) -> Option<&'a [[i32; 2]]> {
        let slot = lane * LOOKAHEAD + number % LOOKAHEAD;
        loop {
            self.receive();
            self.prefetch(lane, id, number, source.frames);
            if number < ATTACK / PAGE {
                return Some(&source.attack.pcm32_frames().unwrap()[number * PAGE..]);
            }
            if self.cache[slot]
                .as_ref()
                .is_some_and(|p| p.key == Some((id, number)))
            {
                break;
            }
            if self.ready.is_abandoned() {
                self.failed = true;
                return None;
            }
            if !self.offline {
                return None;
            }
            thread::sleep(Duration::from_micros(200));
        }
        let page = self.cache[slot].as_ref().unwrap();
        if page.failed {
            self.failed = true;
            return None;
        }
        Some(&page.pcm)
    }
}
