use std::error::Error;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use alsa::pcm::{Access, Format, HwParams, IO, PCM};
use alsa::seq::{
    Addr, Connect, EvCtrl, EvNote, Event, EventType, PortCap, PortSubscribe, PortType, Seq,
};
use alsa::{Direction, ValueOr};
use raspberry_pi_synth::{PolySynth, Waveform};
use rtrb::{Consumer, Producer, RingBuffer};

const SAMPLE_RATE: u32 = 48_000;
const PERIOD: u32 = 128;
const CHANNELS: usize = 2;
const QUEUE_CAPACITY: usize = 256;

#[derive(Clone, Copy)]
enum Message {
    On { note: u8, velocity: u8 },
    Off(u8),
    Control { number: u32, value: u8 },
    Release,
}

fn decode(event: &Event<'_>) -> Option<Message> {
    if event.get_type() == EventType::Controller {
        let control = event.get_data::<EvCtrl>()?;
        return (control.channel == 0 && (0..=127).contains(&control.value)).then_some(
            Message::Control {
                number: control.param,
                value: control.value as u8,
            },
        );
    }
    let note = event.get_data::<EvNote>()?;
    if note.channel != 0 {
        return None;
    }
    match event.get_type() {
        EventType::Noteon if note.velocity != 0 => Some(Message::On {
            note: note.note,
            velocity: note.velocity,
        }),
        EventType::Noteon | EventType::Noteoff => Some(Message::Off(note.note)),
        _ => None,
    }
}

struct TimedMessage {
    at: Instant,
    message: Message,
}

struct MidiSender {
    queue: Producer<TimedMessage>,
    overflow: Arc<AtomicBool>,
}

impl MidiSender {
    fn send(&mut self, at: Instant, message: Message) {
        // Resume accepting events once the consumer starts its overflow reset.
        if !self.overflow.load(Ordering::Acquire)
            && self.queue.push(TimedMessage { at, message }).is_err()
        {
            self.overflow.store(true, Ordering::Release);
        }
    }
}

struct Renderer {
    queue: Consumer<TimedMessage>,
    overflow: Arc<AtomicBool>,
    pending: Option<TimedMessage>,
    synth: PolySynth,
}

impl Renderer {
    fn new() -> (Self, MidiSender) {
        let (producer, consumer) = RingBuffer::new(QUEUE_CAPACITY);
        let overflow = Arc::new(AtomicBool::new(false));
        (
            Self {
                queue: consumer,
                overflow: Arc::clone(&overflow),
                pending: None,
                synth: PolySynth::new(SAMPLE_RATE).unwrap(),
            },
            MidiSender {
                queue: producer,
                overflow,
            },
        )
    }

    fn render(&mut self, start: Instant, mono: &mut [f32], stereo: &mut [i16]) {
        if self.overflow.swap(false, Ordering::AcqRel) {
            self.pending = None;
            for _ in 0..QUEUE_CAPACITY {
                if self.queue.pop().is_err() {
                    break;
                }
            }
            self.apply(Message::Release);
        }

        let mut cursor = 0;
        // Bound the work even if another thread feeds MIDI continuously.
        for _ in 0..QUEUE_CAPACITY {
            let Some(event) = self.pending.take().or_else(|| self.queue.pop().ok()) else {
                break;
            };
            let elapsed = event.at.saturating_duration_since(start);
            let frame =
                (elapsed.as_nanos() * u128::from(SAMPLE_RATE) + 500_000_000) / 1_000_000_000;
            if frame >= mono.len() as u128 {
                self.pending = Some(event);
                break;
            }
            let frame = (frame as usize).max(cursor);
            self.synth.render(&mut mono[cursor..frame]);
            self.apply(event.message);
            cursor = frame;
        }
        self.synth.render(&mut mono[cursor..]);
        for (sample, frame) in mono.iter().zip(stereo.as_chunks_mut::<CHANNELS>().0) {
            frame.fill((sample * f32::from(i16::MAX)).round() as i16);
        }
    }

    fn apply(&mut self, message: Message) {
        match message {
            Message::On { note, velocity } => self.synth.note_on(note, velocity),
            Message::Off(note) => self.synth.note_off(note),
            Message::Release => self.synth.release(),
            Message::Control { number, value } => {
                let mut parameters = self.synth.parameters();
                let unit = f32::from(value) / 127.0;
                match number {
                    7 => parameters.gain_db = -60.0 + 60.0 * unit,
                    70 => {
                        parameters.waveform = if value < 64 {
                            Waveform::Sine
                        } else {
                            Waveform::Saw
                        }
                    }
                    72 => parameters.release_ms = 5.0 + 1_995.0 * unit,
                    73 => parameters.attack_ms = 5.0 + 1_995.0 * unit,
                    74 => parameters.cutoff_hz = 20.0 * 1_000.0_f32.powf(unit),
                    75 => parameters.decay_ms = 5.0 + 1_995.0 * unit,
                    79 => parameters.sustain = unit,
                    _ => return,
                }
                self.synth.set_parameters(parameters);
            }
        }
    }
}

fn open_pcm(device: &str) -> Result<(PCM, usize, usize), Box<dyn Error>> {
    let pcm = PCM::new(device, Direction::Playback, false)?;
    let (period, buffer) = {
        let hw = HwParams::any(&pcm)?;
        hw.set_access(Access::RWInterleaved)?;
        hw.set_format(Format::s16())?;
        hw.set_channels(CHANNELS as u32)?;
        hw.set_rate(SAMPLE_RATE, ValueOr::Nearest)?;
        hw.set_period_size_near(PERIOD.into(), ValueOr::Nearest)?;
        hw.set_buffer_size_near((3 * PERIOD).into())?;
        pcm.hw_params(&hw)?;
        let applied = pcm.hw_params_current()?;
        (
            applied.get_period_size()? as usize,
            applied.get_buffer_size()? as usize,
        )
    };
    let sw = pcm.sw_params_current()?;
    sw.set_avail_min(period as _)?;
    sw.set_start_threshold(buffer.saturating_sub(period).max(period) as _)?;
    pcm.sw_params(&sw)?;
    drop(sw);
    Ok((pcm, period, buffer))
}

fn write_block(pcm: &PCM, io: &IO<'_, i16>, mut samples: &[i16]) -> alsa::Result<()> {
    let mut recovered = false;
    while !samples.is_empty() {
        match io.writei(samples) {
            Ok(0) => return Err(alsa::Error::new("PCM made no progress", libc::EIO)),
            Ok(frames) => samples = &samples[frames * CHANNELS..],
            Err(error) if !recovered => {
                pcm.try_recover(error, true)?;
                recovered = true;
            }
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

fn open_midi(source: &str) -> Result<(Seq, Addr), Box<dyn Error>> {
    let seq = Seq::open(None, Some(Direction::Capture), true)?;
    seq.set_client_name(c"Raspberry Pi Synth")?;
    let (client, port) = source
        .split_once(':')
        .ok_or("expected numeric MIDI client:port")?;
    let sender = Addr {
        client: i32::from(client.parse::<u8>()?),
        port: i32::from(port.parse::<u8>()?),
    };
    let port = seq.create_simple_port(
        c"MIDI In",
        PortCap::WRITE | PortCap::SUBS_WRITE,
        PortType::MIDI_GENERIC | PortType::APPLICATION,
    )?;
    let subscription = PortSubscribe::empty()?;
    subscription.set_sender(sender);
    subscription.set_dest(Addr {
        client: seq.client_id()?,
        port,
    });
    seq.subscribe_port(&subscription)?;
    Ok((seq, sender))
}

fn read_midi(seq: Seq, source: Addr, mut sender: MidiSender) -> alsa::Result<()> {
    let mut input = seq.input();
    loop {
        match input.event_input() {
            Ok(event) if event.get_type() == EventType::PortUnsubscribed => {
                if event
                    .get_data::<Connect>()
                    .is_some_and(|link| link.sender == source)
                {
                    sender.send(Instant::now(), Message::Release);
                }
            }
            Ok(event) if event.get_source() == source => {
                if let Some(message) = decode(&event) {
                    sender.send(Instant::now(), message);
                }
            }
            Ok(_) => {}
            Err(error) if error.errno() == libc::EAGAIN => {
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(error) if error.errno() == libc::ENOSPC => {
                sender.overflow.store(true, Ordering::Release);
            }
            Err(error) => return Err(error),
        }
    }
}

fn play(source: &str, device: &str) -> Result<(), Box<dyn Error>> {
    let (seq, source) = open_midi(source)?;
    let (pcm, period, buffer) = open_pcm(device)?;
    let io = pcm.io_i16()?;
    let (mut renderer, sender) = Renderer::new();
    std::thread::spawn(move || {
        if let Err(error) = read_midi(seq, source, sender) {
            eprintln!("ALSA MIDI input stopped: {error}");
        }
    });
    eprintln!(
        "PCM {device}: {SAMPLE_RATE} Hz stereo, {period} frames/period, {buffer} frames/buffer"
    );
    let lookback = Duration::from_secs_f64(period as f64 / f64::from(SAMPLE_RATE));
    let mut mono = vec![0.0; period];
    let mut stereo = vec![0; period * CHANNELS];
    loop {
        if renderer.queue.is_abandoned() {
            return Err("ALSA MIDI input closed".into());
        }
        renderer.render(Instant::now() - lookback, &mut mono, &mut stereo);
        write_block(&pcm, &io, &stereo)?;
    }
}

fn simulated_note(
    sender: &mut MidiSender,
    start: Instant,
    frame: u32,
    kind: EventType,
    velocity: u8,
) {
    let event = Event::new(
        kind,
        &EvNote {
            channel: 0,
            note: 69,
            velocity,
            off_velocity: 0,
            duration: 0,
        },
    );
    // Round up to the first nanosecond represented by the target sample frame.
    let nanos = (u64::from(frame) * 1_000_000_000).div_ceil(u64::from(SAMPLE_RATE));
    sender.send(start + Duration::from_nanos(nanos), decode(&event).unwrap());
}

fn simulate() -> Result<(), Box<dyn Error>> {
    let (pcm, period, _) = open_pcm("null")?;
    let io = pcm.io_i16()?;

    for release in [EventType::Noteoff, EventType::Noteon] {
        let (mut renderer, mut sender) = Renderer::new();
        let start = Instant::now();
        simulated_note(&mut sender, start, 32, EventType::Noteon, 127);
        simulated_note(&mut sender, start, 400, release, 0);
        let frames = 768_usize.div_ceil(period) * period;
        let mut mono = vec![0.0; period];
        let mut stereo = vec![0; frames * CHANNELS];
        for (index, block) in stereo.chunks_exact_mut(period * CHANNELS).enumerate() {
            let nanos =
                (index as u64 * period as u64 * 1_000_000_000).div_ceil(u64::from(SAMPLE_RATE));
            renderer.render(start + Duration::from_nanos(nanos), &mut mono, block);
            write_block(&pcm, &io, block)?;
        }
        if stereo[..33 * CHANNELS].iter().any(|&sample| sample != 0)
            || stereo[33 * CHANNELS] == 0
            || stereo[638 * CHANNELS] == 0
            || stereo[639 * CHANNELS..].iter().any(|&sample| sample != 0)
            || stereo
                .as_chunks::<CHANNELS>()
                .0
                .iter()
                .any(|frame| frame[0] != frame[1])
        {
            return Err("unexpected onset, release or stereo PCM samples".into());
        }
    }

    let (mut renderer, mut sender) = Renderer::new();
    let start = Instant::now();
    simulated_note(&mut sender, start, 0, EventType::Noteon, 127);
    let mut mono = [0.0; 512];
    let mut stereo = [0; 512 * CHANNELS];
    renderer.render(start, &mut mono, &mut stereo);
    for _ in 0..QUEUE_CAPACITY {
        simulated_note(&mut sender, start, 0, EventType::Noteon, 127);
    }
    simulated_note(&mut sender, start, 0, EventType::Noteoff, 0);
    renderer.render(start, &mut mono, &mut stereo);
    if !stereo[..239 * CHANNELS].iter().any(|&sample| sample != 0)
        || stereo[239 * CHANNELS..].iter().any(|&sample| sample != 0)
    {
        return Err("queue overflow did not release the active note".into());
    }
    write_block(&pcm, &io, &stereo)?;
    simulated_note(&mut sender, start, 0, EventType::Noteon, 127);
    renderer.render(start, &mut mono, &mut stereo);
    if !stereo.iter().any(|&sample| sample != 0) {
        return Err("MIDI input did not resume after queue overflow".into());
    }
    write_block(&pcm, &io, &stereo)?;
    let gain_change = Event::new(
        EventType::Controller,
        &EvCtrl {
            channel: 0,
            param: 7,
            value: 0,
        },
    );
    sender.send(
        start,
        decode(&gain_change).ok_or("gain CC was not decoded")?,
    );
    renderer.render(start, &mut mono, &mut stereo);
    let peak = |samples: &[i16]| {
        samples
            .iter()
            .map(|sample| sample.unsigned_abs())
            .max()
            .unwrap_or(0)
    };
    if peak(&stereo[..16 * CHANNELS]) < 1_000
        || !(1..=10).contains(&peak(&stereo[480 * CHANNELS..]))
    {
        return Err("gain CC did not ramp to -60 dB".into());
    }
    write_block(&pcm, &io, &stereo)?;
    pcm.drain()?;
    println!(
        "ALSA null: 48 kHz stereo, MIDI onset, both release events, queue overflow, and gain CC verified."
    );
    Ok(())
}

pub fn run() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [mode] if mode == "--simulate" => simulate(),
        [source, device] => play(source, device),
        _ => {
            Err("usage: synth <ALSA MIDI client:port> <ALSA PCM device> | synth --simulate".into())
        }
    }
}
