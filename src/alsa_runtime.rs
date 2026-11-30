use std::error::Error;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use alsa::pcm::{Access, Format, HwParams, IO, PCM};
use alsa::seq::{
    Addr, ClientIter, Connect, EvCtrl, EvNote, Event, EventType, PortCap, PortIter, PortSubscribe,
    PortType, Seq,
};
use alsa::{Direction, ValueOr};
use raspberry_pi_synth::{Parameters, PolySynth, Waveform, preset};
use rtrb::{Consumer, Producer, RingBuffer};

use crate::monitor::{self, EngineState, Publisher, Status};

const SAMPLE_RATE: u32 = 48_000;
const PERIOD: u32 = 128;
const CHANNELS: usize = 2;
const QUEUE_CAPACITY: usize = 256;
const RECONNECT_DELAY: Duration = Duration::from_secs(1);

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
    accept_after: Option<Instant>,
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
                accept_after: None,
            },
            MidiSender {
                queue: producer,
                overflow,
            },
        )
    }

    fn restart_pcm(&mut self, now: Instant) {
        self.synth.reset_voices();
        self.accept_after = Some(now);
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
            if self.accept_after.is_some_and(|cutoff| event.at < cutoff) {
                continue;
            }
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

fn open_pcm(device: &str) -> alsa::Result<(PCM, usize, usize)> {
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

fn write_block(pcm: &PCM, io: &IO<'_, i16>, samples: &[i16], xruns: &mut u64) -> alsa::Result<()> {
    write_pcm(
        samples,
        xruns,
        |samples| io.writei(samples),
        |error| pcm.try_recover(error, true),
    )
}

fn write_pcm(
    mut samples: &[i16],
    xruns: &mut u64,
    mut write: impl FnMut(&[i16]) -> alsa::Result<usize>,
    mut recover: impl FnMut(alsa::Error) -> alsa::Result<()>,
) -> alsa::Result<()> {
    let mut recovered = false;
    while !samples.is_empty() {
        match write(samples) {
            Ok(0) => return Err(alsa::Error::new("PCM made no progress", libc::EIO)),
            Ok(frames) => samples = &samples[frames * CHANNELS..],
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

fn device_unavailable(error: &alsa::Error) -> bool {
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

struct MidiIdentity {
    client: String,
    port: String,
}

impl MidiIdentity {
    fn from_address(seq: &Seq, address: Addr) -> alsa::Result<Self> {
        Ok(Self {
            client: seq
                .get_any_client_info(address.client)?
                .get_name()?
                .to_owned(),
            port: seq.get_any_port_info(address)?.get_name()?.to_owned(),
        })
    }

    fn resolve(&self, seq: &Seq) -> Option<Addr> {
        let mut matches = ClientIter::new(seq)
            .filter(|client| client.get_name().is_ok_and(|name| name == self.client))
            .flat_map(|client| PortIter::new(seq, client.get_client()))
            .filter(|port| {
                port.get_capability()
                    .contains(PortCap::READ | PortCap::SUBS_READ)
                    && port.get_name().is_ok_and(|name| name == self.port)
            })
            .map(|port| Addr {
                client: port.get_client(),
                port: port.get_port(),
            });
        let address = matches.next()?;
        matches.next().is_none().then_some(address)
    }
}

fn midi_address(source: &str) -> Result<Addr, Box<dyn Error>> {
    let (client, port) = source
        .split_once(':')
        .ok_or("expected numeric MIDI client:port")?;
    Ok(Addr {
        client: i32::from(client.parse::<u8>()?),
        port: i32::from(port.parse::<u8>()?),
    })
}

fn connect_midi(
    initial: Addr,
    identity: &mut Option<MidiIdentity>,
) -> alsa::Result<(Seq, Addr, Addr)> {
    let seq = Seq::open(None, Some(Direction::Capture), true)?;
    seq.set_client_name(c"Raspberry Pi Synth")?;
    let source = match identity {
        Some(known) => known
            .resolve(&seq)
            .ok_or_else(|| alsa::Error::new("MIDI device missing or ambiguous", libc::ENODEV))?,
        None => initial,
    };
    let name = MidiIdentity::from_address(&seq, source)?;
    let port = seq.create_simple_port(
        c"MIDI In",
        PortCap::WRITE | PortCap::SUBS_WRITE,
        PortType::MIDI_GENERIC | PortType::APPLICATION,
    )?;
    let dest = Addr {
        client: seq.client_id()?,
        port,
    };
    let subscription = PortSubscribe::empty()?;
    subscription.set_sender(source);
    subscription.set_dest(dest);
    seq.subscribe_port(&subscription)?;
    *identity = Some(name);
    Ok((seq, source, dest))
}

fn receive_midi(seq: Seq, source: Addr, dest: Addr, sender: &mut MidiSender) -> alsa::Result<()> {
    let mut input = seq.input();
    loop {
        match input.event_input() {
            Ok(event) if event.get_type() == EventType::PortUnsubscribed => {
                if event
                    .get_data::<Connect>()
                    .is_some_and(|link| link.sender == source && link.dest == dest)
                {
                    return Ok(());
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

fn read_midi(initial: Addr, mut sender: MidiSender, connected: Arc<AtomicBool>) {
    let mut identity = None;
    let mut reported = false;
    loop {
        match connect_midi(initial, &mut identity) {
            Ok((seq, source, dest)) => {
                connected.store(true, Ordering::Relaxed);
                eprintln!("MIDI connected: {}:{}", source.client, source.port);
                if let Err(error) = receive_midi(seq, source, dest, &mut sender) {
                    eprintln!("ALSA MIDI input interrupted: {error}");
                }
                connected.store(false, Ordering::Relaxed);
                sender.send(Instant::now(), Message::Release);
                eprintln!("MIDI disconnected; waiting for input");
                reported = true;
            }
            Err(error) if !reported => {
                eprintln!("Waiting for MIDI: {error}");
                reported = true;
            }
            Err(_) => {}
        }
        std::thread::sleep(RECONNECT_DELAY);
    }
}

fn changed_preset(previous: &mut Vec<u8>, bytes: Vec<u8>) -> Option<std::io::Result<Parameters>> {
    if bytes == *previous {
        return None;
    }
    *previous = bytes;
    Some(preset::decode(previous))
}

fn watch_preset(path: PathBuf, initial: Vec<u8>, mut updates: Producer<Parameters>) {
    let mut previous = initial;
    let mut pending = None;
    let mut read_failed = false;
    loop {
        std::thread::sleep(Duration::from_millis(250));
        if updates.is_abandoned() {
            return;
        }
        match preset::read(&path) {
            Ok(bytes) => {
                read_failed = false;
                if let Some(change) = changed_preset(&mut previous, bytes) {
                    pending = match change {
                        Ok(parameters) => Some(parameters),
                        Err(error) => {
                            eprintln!("Ignoring invalid preset {}: {error}", path.display());
                            None
                        }
                    };
                }
            }
            Err(error) if !read_failed => {
                eprintln!("Could not reload preset {}: {error}", path.display());
                read_failed = true;
            }
            Err(_) => {}
        }
        if let Some(parameters) = pending
            && updates.push(parameters).is_ok()
        {
            pending = None;
        }
    }
}

fn publish_monitor(
    publisher: &mut Option<Publisher>,
    renderer: &Renderer,
    midi_connected: &AtomicBool,
    pcm_period: Option<usize>,
    xruns: u64,
) {
    if let Some(publisher) = publisher {
        publisher.publish(Instant::now(), || {
            let status = Status {
                engine_state: if pcm_period.is_some() {
                    EngineState::Running
                } else {
                    EngineState::WaitingForPcm
                },
                midi_connected: midi_connected.load(Ordering::Relaxed),
                pcm_connected: pcm_period.is_some(),
                active_voices: if pcm_period.is_some() {
                    renderer.synth.active_voice_count()
                } else {
                    0
                },
                xruns,
                sample_rate_hz: pcm_period.map(|_| SAMPLE_RATE),
                period_frames: pcm_period,
            };
            (status, renderer.synth.parameters())
        });
    }
}

fn play(
    source: &str,
    device: &str,
    preset_path: Option<&Path>,
    enable_monitor: bool,
) -> Result<(), Box<dyn Error>> {
    let source = midi_address(source)?;
    let (mut renderer, sender) = Renderer::new();
    let mut presets = if let Some(path) = preset_path {
        let bytes = preset::read(path)?;
        renderer.synth.set_parameters(preset::decode(&bytes)?);
        let (producer, consumer) = RingBuffer::new(1);
        let path = path.to_owned();
        std::thread::spawn(move || watch_preset(path, bytes, producer));
        Some(consumer)
    } else {
        None
    };
    let mut publisher = if enable_monitor {
        let preset_name = preset_path
            .and_then(Path::file_stem)
            .map(|name| name.to_string_lossy().into_owned());
        Some(monitor::start(preset_name)?)
    } else {
        None
    };
    let midi_connected = Arc::new(AtomicBool::new(false));
    let input_status = Arc::clone(&midi_connected);
    std::thread::spawn(move || read_midi(source, sender, input_status));

    let mut xruns = 0;
    let mut reopening = false;
    let mut unavailable_reported = false;
    loop {
        let (pcm, period, buffer) = match open_pcm(device) {
            Ok(opened) => opened,
            Err(error) if device_unavailable(&error) => {
                if !unavailable_reported {
                    eprintln!("Waiting for PCM {device}: {error}");
                    unavailable_reported = true;
                }
                publish_monitor(&mut publisher, &renderer, &midi_connected, None, xruns);
                std::thread::sleep(RECONNECT_DELAY);
                continue;
            }
            Err(error) => return Err(error.into()),
        };
        unavailable_reported = false;
        let io = pcm.io_i16()?;
        eprintln!(
            "PCM {device}: {SAMPLE_RATE} Hz stereo, {period} frames/period, {buffer} frames/buffer"
        );
        let lookback = Duration::from_secs_f64(period as f64 / f64::from(SAMPLE_RATE));
        let mut mono = vec![0.0; period];
        let mut stereo = vec![0; period * CHANNELS];
        if reopening {
            renderer.restart_pcm(Instant::now());
        }
        let mut result = write_block(&pcm, &io, &stereo, &mut xruns);
        while result.is_ok() {
            if let Some(updates) = &mut presets
                && let Ok(parameters) = updates.pop()
            {
                renderer.synth.set_parameters(parameters);
            }
            renderer.render(Instant::now() - lookback, &mut mono, &mut stereo);
            let previous_xruns = xruns;
            result = write_block(&pcm, &io, &stereo, &mut xruns);
            if xruns != previous_xruns {
                eprintln!("PCM xruns since launch: {xruns}");
            }
            if result.is_ok() {
                publish_monitor(
                    &mut publisher,
                    &renderer,
                    &midi_connected,
                    Some(period),
                    xruns,
                );
            }
        }
        if let Err(error) = result {
            if !device_unavailable(&error) && error.errno() != libc::EPIPE {
                return Err(error.into());
            }
            eprintln!("PCM {device} interrupted: {error}; reopening");
            reopening = true;
            drop(io);
            drop(pcm);
            publish_monitor(&mut publisher, &renderer, &midi_connected, None, xruns);
            std::thread::sleep(RECONNECT_DELAY);
        }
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
    let mut xruns = 0;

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
            write_block(&pcm, &io, block, &mut xruns)?;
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
    write_block(&pcm, &io, &stereo, &mut xruns)?;
    simulated_note(&mut sender, start, 0, EventType::Noteon, 127);
    renderer.render(start, &mut mono, &mut stereo);
    if !stereo.iter().any(|&sample| sample != 0) {
        return Err("MIDI input did not resume after queue overflow".into());
    }
    write_block(&pcm, &io, &stereo, &mut xruns)?;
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
    write_block(&pcm, &io, &stereo, &mut xruns)?;
    pcm.drain()?;
    println!(
        "ALSA null: 48 kHz stereo, MIDI onset, both release events, queue overflow, and gain CC verified."
    );
    Ok(())
}

const USAGE: &str = "usage: synth <MIDI client:port> <PCM device> [--preset PATH] [--monitor] | synth --save-preset PATH [SOURCE] | synth --simulate";

pub fn run() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [mode] if mode == "--simulate" => simulate(),
        [mode, destination] if mode == "--save-preset" => {
            Ok(preset::save(Path::new(destination), Parameters::default())?)
        }
        [mode, destination, source] if mode == "--save-preset" => {
            let parameters = preset::decode(&preset::read(Path::new(source))?)?;
            Ok(preset::save(Path::new(destination), parameters)?)
        }
        [source, device, options @ ..] if !source.starts_with('-') => {
            let (preset_path, monitor) = match options {
                [] => (None, false),
                [flag] if flag == "--monitor" => (None, true),
                [option, path] if option == "--preset" => (Some(Path::new(path)), false),
                [option, path, flag] if option == "--preset" && flag == "--monitor" => {
                    (Some(Path::new(path)), true)
                }
                [flag, option, path] if flag == "--monitor" && option == "--preset" => {
                    (Some(Path::new(path)), true)
                }
                _ => return Err(USAGE.into()),
            };
            play(source, device, preset_path, monitor)
        }
        _ => Err(USAGE.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xrun_is_counted_and_unwritten_frames_are_retried() {
        let mut xruns = 0;
        let mut calls = 0;
        let mut recoveries = 0;
        let samples = [1, 1, 2, 2, 3, 3];
        write_pcm(
            &samples,
            &mut xruns,
            |pending| {
                calls += 1;
                match calls {
                    1 => {
                        assert_eq!(pending, samples);
                        Ok(1)
                    }
                    2 => {
                        assert_eq!(pending, &samples[2..]);
                        Err(alsa::Error::new("simulated xrun", libc::EPIPE))
                    }
                    _ => {
                        assert_eq!(pending, &samples[2..]);
                        Ok(2)
                    }
                }
            },
            |error| {
                assert_eq!(error.errno(), libc::EPIPE);
                recoveries += 1;
                Ok(())
            },
        )
        .unwrap();
        assert_eq!((calls, recoveries, xruns), (3, 1, 1));

        let disconnected = write_pcm(
            &samples,
            &mut xruns,
            |_| Err(alsa::Error::new("simulated device removal", libc::ENODEV)),
            |_| panic!("removed PCM must be reopened"),
        )
        .unwrap_err();
        assert!(device_unavailable(&disconnected));
        assert_eq!(xruns, 1);
    }

    #[test]
    fn invalid_preset_reload_keeps_current_settings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("patch.json");
        preset::save(&path, Parameters::default()).unwrap();
        let mut previous = preset::read(&path).unwrap();
        let (mut renderer, _) = Renderer::new();
        let changed = Parameters {
            waveform: Waveform::Saw,
            gain_db: -12.0,
            ..renderer.synth.parameters()
        };
        preset::save(&path, changed).unwrap();
        let parameters = changed_preset(&mut previous, preset::read(&path).unwrap())
            .unwrap()
            .unwrap();
        assert!(renderer.synth.set_parameters(parameters));

        std::fs::write(&path, b"{invalid").unwrap();
        assert!(
            changed_preset(&mut previous, preset::read(&path).unwrap())
                .unwrap()
                .is_err()
        );
        assert!(changed_preset(&mut previous, preset::read(&path).unwrap()).is_none());
        assert_eq!(renderer.synth.parameters(), changed);
    }

    #[test]
    fn midi_release_fades_and_pcm_reopen_ignores_queued_notes() {
        let (mut renderer, mut sender) = Renderer::new();
        let start = Instant::now();
        let mut mono = [0.0; 512];
        let mut stereo = [0; 512 * CHANNELS];
        let parameters = Parameters {
            gain_db: -6.0,
            ..renderer.synth.parameters()
        };
        assert!(renderer.synth.set_parameters(parameters));

        simulated_note(&mut sender, start, 0, EventType::Noteon, 127);
        renderer.render(start, &mut mono, &mut stereo);
        assert!(stereo.iter().any(|&sample| sample != 0));

        sender.send(start, Message::Release);
        renderer.render(start, &mut mono, &mut stereo);
        assert!(stereo[..239 * CHANNELS].iter().any(|&sample| sample != 0));
        assert!(stereo[239 * CHANNELS..].iter().all(|&sample| sample == 0));

        simulated_note(&mut sender, start, 0, EventType::Noteon, 127);
        renderer.render(start, &mut mono, &mut stereo);
        assert!(stereo.iter().any(|&sample| sample != 0));
        simulated_note(&mut sender, start, 0, EventType::Noteon, 127);

        let mut xruns = 0;
        for reopened in [false, true] {
            let (pcm, _, _) = open_pcm("null").unwrap();
            let io = pcm.io_i16().unwrap();
            if reopened {
                let now = start + Duration::from_millis(20);
                renderer.restart_pcm(now);
                renderer.render(now, &mut mono, &mut stereo);
                assert!(stereo.iter().all(|&sample| sample == 0));
                assert_eq!(renderer.synth.parameters(), parameters);
                write_block(&pcm, &io, &stereo, &mut xruns).unwrap();
                simulated_note(&mut sender, now, 0, EventType::Noteon, 127);
                renderer.render(now, &mut mono, &mut stereo);
                assert!(stereo.iter().any(|&sample| sample != 0));
            }
            write_block(&pcm, &io, &stereo, &mut xruns).unwrap();
            pcm.drain().unwrap();
        }
        assert_eq!(xruns, 0);
    }
}
