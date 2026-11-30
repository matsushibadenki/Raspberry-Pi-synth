use std::error::Error;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use alsa::Direction;
use alsa::poll::{self, Descriptors, Flags};
use alsa::seq::{Connect, EvCtrl, EvNote, Event, EventType};
use raspberry_pi_synth::PolySynth;
use raspberry_pi_synth::audio::{MixStrip, StereoFrame};
use raspberry_pi_synth::effects::{self, StereoDelay};
use raspberry_pi_synth::hardware::midi::{
    self as midi_device, Connection, InputName, InputSelector,
};
use raspberry_pi_synth::hardware::pcm::{
    self as pcm_output, Config, Encoding, RATES, Settings, device_unavailable, write_block,
};
use raspberry_pi_synth::midi::{Block, Message};
use raspberry_pi_synth::preset::{self, OutputParameters, Patch};
use rtrb::{Consumer, Producer, RingBuffer};

use crate::monitor::{self, EngineState, Publisher, Status};

const QUEUE_CAPACITY: usize = 256;
const RECONNECT_DELAY: Duration = Duration::from_secs(1);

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
        // Resume accepting events after the consumer drains and resets.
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
    sample_rate: u32,
    accept_after: Option<Instant>,
}

impl Renderer {
    fn new(sample_rate: u32) -> (Self, MidiSender) {
        let (producer, consumer) = RingBuffer::new(QUEUE_CAPACITY);
        let overflow = Arc::new(AtomicBool::new(false));
        (
            Self {
                queue: consumer,
                overflow: Arc::clone(&overflow),
                pending: None,
                synth: PolySynth::new(sample_rate).unwrap(),
                sample_rate,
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

    #[cfg(test)]
    fn render(&mut self, start: Instant, mono: &mut [f32]) {
        self.render_events(start, mono, |_, _| {});
    }

    fn render_events(
        &mut self,
        start: Instant,
        mono: &mut [f32],
        mut on_event: impl FnMut(usize, Message),
    ) {
        if self.overflow.load(Ordering::Acquire) {
            self.pending = None;
            for _ in 0..QUEUE_CAPACITY {
                if self.queue.pop().is_err() {
                    break;
                }
            }
            self.synth.apply_midi(Message::InputReset);
            self.overflow.store(false, Ordering::Release);
        }

        let frames = mono.len();
        let mut block = Block::new(&mut self.synth, mono);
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
                (elapsed.as_nanos() * u128::from(self.sample_rate) + 500_000_000) / 1_000_000_000;
            if frame >= frames as u128 {
                self.pending = Some(event);
                break;
            }
            block.apply_at(frame as usize, event.message);
            on_event(block.position(), event.message);
        }
        block.finish();
    }
}

fn receive_midi(connection: Connection, channel: u8, sender: &mut MidiSender) -> alsa::Result<()> {
    let Connection {
        seq,
        source,
        destination,
    } = connection;
    let descriptors = (&seq, Some(Direction::Capture));
    let mut poll_fds = descriptors.get()?;
    if poll_fds.is_empty() {
        return Err(alsa::Error::new(
            "MIDI input has no poll descriptors",
            libc::ENODEV,
        ));
    }
    let mut input = seq.input();
    loop {
        match input.event_input() {
            Ok(event) if event.get_type() == EventType::PortUnsubscribed => {
                if event
                    .get_data::<Connect>()
                    .is_some_and(|link| link.sender == source && link.dest == destination)
                {
                    return Ok(());
                }
            }
            Ok(event) if event.get_source() == source => {
                if let Some(message) = midi_device::decode(&event, channel) {
                    sender.send(Instant::now(), message);
                }
            }
            Ok(_) => {}
            Err(error) if error.errno() == libc::EAGAIN => match poll::poll(&mut poll_fds, -1) {
                Ok(_) => {
                    if descriptors
                        .revents(&poll_fds)?
                        .intersects(Flags::ERR | Flags::HUP | Flags::NVAL)
                    {
                        return Err(alsa::Error::new("MIDI input disconnected", libc::ENODEV));
                    }
                }
                Err(error) if error.errno() == libc::EINTR => {}
                Err(error) => return Err(error),
            },
            Err(error) if error.errno() == libc::ENOSPC => {
                sender.overflow.store(true, Ordering::Release);
            }
            Err(error) => return Err(error),
        }
    }
}

fn read_midi(
    mut selection: InputSelector,
    channel: u8,
    mut sender: MidiSender,
    connected: Arc<AtomicBool>,
) {
    let mut reported = false;
    loop {
        match midi_device::connect(&mut selection) {
            Ok(connection) => {
                let source = connection.source;
                connected.store(true, Ordering::Relaxed);
                eprintln!("MIDI connected: {}:{}", source.client, source.port);
                if let Err(error) = receive_midi(connection, channel, &mut sender) {
                    eprintln!("ALSA MIDI input interrupted: {error}");
                }
                connected.store(false, Ordering::Relaxed);
                sender.send(Instant::now(), Message::InputReset);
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

fn changed_preset(previous: &mut Vec<u8>, bytes: Vec<u8>) -> Option<std::io::Result<Patch>> {
    if bytes == *previous {
        return None;
    }
    *previous = bytes;
    Some(preset::decode_patch(previous))
}

struct PresetLink {
    updates: Consumer<Patch>,
    saves: Producer<Patch>,
    save_requested: Arc<AtomicBool>,
}

impl PresetLink {
    fn start(path: PathBuf, bytes: Vec<u8>) -> std::io::Result<Self> {
        let (updates, receive_updates) = RingBuffer::new(1);
        let (saves, receive_saves) = RingBuffer::new(1);
        let save_requested = Arc::new(AtomicBool::new(false));
        signal_hook::flag::register(libc::SIGUSR1, Arc::clone(&save_requested))?;
        eprintln!("Save current preset: kill -USR1 {}", std::process::id());
        std::thread::spawn(move || watch_preset(path, bytes, updates, receive_saves));
        Ok(Self {
            updates: receive_updates,
            saves,
            save_requested,
        })
    }

    fn service(&mut self, synth: &mut PolySynth, output: &mut OutputStage) {
        if let Ok(patch) = self.updates.pop() {
            synth.set_parameters(patch.parameters);
            output.set(patch.output);
        }
        if self.save_requested.load(Ordering::Relaxed)
            && self.saves.slots() > 0
            && self.save_requested.swap(false, Ordering::Relaxed)
        {
            let patch = Patch {
                parameters: synth.parameters(),
                output: output.parameters,
            };
            // This thread is the only producer. Once a slot is free it cannot
            // become full before this push.
            let _ = self.saves.push(patch);
        }
    }
}

fn watch_preset(
    path: PathBuf,
    mut previous: Vec<u8>,
    mut updates: Producer<Patch>,
    mut saves: Consumer<Patch>,
) {
    let mut pending = None;
    let mut read_failed = false;
    let mut next_read = Instant::now();
    while !updates.is_abandoned() {
        if let Ok(patch) = saves.pop() {
            match preset::save_patch(&path, patch) {
                Ok(bytes) => {
                    previous = bytes;
                    pending = None;
                    eprintln!("Saved preset {}", path.display());
                }
                Err(error) => eprintln!("Could not save preset {}: {error}", path.display()),
            }
        }
        let now = Instant::now();
        if now >= next_read {
            next_read = now + Duration::from_millis(250);
            match preset::read(&path) {
                Ok(bytes) => {
                    read_failed = false;
                    if let Some(change) = changed_preset(&mut previous, bytes) {
                        pending = match change {
                            Ok(patch) => Some(patch),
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
        }
        if let Some(patch) = pending
            && updates.push(patch).is_ok()
        {
            pending = None;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn publish_monitor(
    publisher: &mut Option<Publisher>,
    renderer: &Renderer,
    output: &OutputStage,
    midi_connected: &AtomicBool,
    pcm_config: Option<Config>,
    xruns: u64,
) {
    if let Some(publisher) = publisher {
        publisher.publish(Instant::now(), || {
            let status = Status {
                engine_state: if pcm_config.is_some() {
                    EngineState::Running
                } else {
                    EngineState::WaitingForPcm
                },
                midi_connected: midi_connected.load(Ordering::Relaxed),
                pcm_connected: pcm_config.is_some(),
                active_voices: if pcm_config.is_some() {
                    renderer.synth.active_voice_count()
                } else {
                    0
                },
                xruns,
                sample_rate_hz: pcm_config.map(|config| config.rate),
                period_frames: pcm_config.map(|config| config.period),
                pcm_format: pcm_config.map(|config| config.encoding.name()),
            };
            (status, renderer.synth.parameters(), output.parameters)
        });
    }
}

#[derive(Default)]
struct OutputOverrides {
    pan: Option<f32>,
    gain: Option<f32>,
    delay_time: Option<f32>,
    feedback: Option<f32>,
    mix: Option<f32>,
}

impl OutputOverrides {
    fn apply(self, mut parameters: OutputParameters) -> OutputParameters {
        if let Some(value) = self.pan {
            parameters.mix.pan = value;
        }
        if let Some(value) = self.gain {
            parameters.mix.gain_db = value;
        }
        if let Some(value) = self.delay_time {
            parameters.delay.time_ms = value;
            parameters.delay_enabled = true;
        }
        if let Some(value) = self.feedback {
            parameters.delay.feedback = value;
        }
        if let Some(value) = self.mix {
            parameters.delay.mix = value;
        }
        parameters
    }
}

fn output_cc(message: Message) -> Option<(u8, u8)> {
    match message {
        Message::ControlChange {
            number: number @ (10 | 11 | 16..=19),
            value,
        } => Some((number, value)),
        _ => None,
    }
}

struct OutputStage {
    strip: MixStrip,
    delay: StereoDelay,
    parameters: OutputParameters,
    controls: [(usize, u8, u8); QUEUE_CAPACITY],
}

impl OutputStage {
    fn new(rate: u32, parameters: OutputParameters) -> Result<Self, Box<dyn Error>> {
        let strip = MixStrip::new(rate, parameters.mix)
            .ok_or("pan must be between -1 and 1 and mix gain between -60 and 12 dB")?;
        if !parameters.is_valid() {
            return Err("delay time must be 1–2000 ms, feedback 0–0.95, and mix 0–1".into());
        }
        let mut delay_settings = parameters.delay;
        if !parameters.delay_enabled {
            delay_settings.mix = 0.0;
        }
        let delay = StereoDelay::new(rate, delay_settings)
            .ok_or("delay time must be 1–2000 ms, feedback 0–0.95, and mix 0–1")?;
        Ok(Self {
            strip,
            delay,
            parameters,
            controls: [(0, 0, 0); QUEUE_CAPACITY],
        })
    }

    fn set(&mut self, parameters: OutputParameters) {
        if parameters.mix != self.parameters.mix {
            self.strip.set(parameters.mix);
        }
        if parameters.delay.time_ms != self.parameters.delay.time_ms {
            self.delay.set_time(parameters.delay.time_ms);
        }
        self.delay.set_controls(
            parameters.delay.feedback,
            if parameters.delay_enabled {
                parameters.delay.mix
            } else {
                0.0
            },
        );
        self.parameters = parameters;
    }

    fn apply_control(&mut self, number: u8, value: u8) {
        let unit = f32::from(value) / 127.0;
        let mut parameters = self.parameters;
        match number {
            10 => {
                let centered = f32::from(value) - 64.0;
                parameters.mix.pan = centered / if centered < 0.0 { 64.0 } else { 63.0 };
            }
            11 => parameters.mix.gain_db = -60.0 + 60.0 * unit,
            16 => parameters.delay.time_ms = 1.0 + 1_999.0 * unit,
            17 => parameters.delay.feedback = 0.95 * unit,
            18 => parameters.delay.mix = unit,
            19 => parameters.delay_enabled = value >= 64,
            _ => return,
        }
        self.set(parameters);
    }

    fn render(
        &mut self,
        renderer: &mut Renderer,
        start: Instant,
        mono: &mut [f32],
        stereo: &mut [StereoFrame],
    ) {
        let mut count = 0;
        renderer.render_events(start, mono, |frame, message| {
            if let Some((number, value)) = output_cc(message) {
                // The renderer consumes at most QUEUE_CAPACITY events per block.
                self.controls[count] = (frame, number, value);
                count += 1;
            }
        });
        let mut cursor = 0;
        for index in 0..count {
            let (frame, number, value) = self.controls[index];
            self.process(&mono[cursor..frame], &mut stereo[cursor..frame]);
            self.apply_control(number, value);
            cursor = frame;
        }
        self.process(&mono[cursor..], &mut stereo[cursor..]);
    }

    fn process(&mut self, mono: &[f32], stereo: &mut [StereoFrame]) {
        stereo.fill([0.0; 2]);
        self.strip.mix_mono(mono, stereo);
        self.delay.process(stereo);
        effects::limit_peaks(stereo);
    }

    fn reset(&mut self) {
        self.delay.clear();
    }
}

fn play(source: InputSelector, device: &str, options: Options<'_>) -> Result<(), Box<dyn Error>> {
    let Options {
        settings,
        preset_path,
        monitor: enable_monitor,
        midi_channel,
        output,
    } = options;
    let (mut renderer, sender) = Renderer::new(settings.rate);
    let (patch, mut presets) = if let Some(path) = preset_path {
        let bytes = preset::read(path)?;
        let patch = preset::decode_patch(&bytes)?;
        (patch, Some(PresetLink::start(path.to_owned(), bytes)?))
    } else {
        (Patch::default(), None)
    };
    renderer.synth.set_parameters(patch.parameters);
    let mut output = OutputStage::new(settings.rate, output.apply(patch.output))?;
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
    std::thread::spawn(move || read_midi(source, midi_channel.unwrap_or(0), sender, input_status));

    let mut xruns = 0;
    let mut reopening = false;
    let mut unavailable_reported = false;
    loop {
        if let Some(presets) = &mut presets {
            presets.service(&mut renderer.synth, &mut output);
        }
        let (pcm, config) = match pcm_output::open(device, settings) {
            Ok(opened) => opened,
            Err(error) if device_unavailable(&error) => {
                if !unavailable_reported {
                    eprintln!("Waiting for PCM {device}: {error}");
                    unavailable_reported = true;
                }
                publish_monitor(
                    &mut publisher,
                    &renderer,
                    &output,
                    &midi_connected,
                    None,
                    xruns,
                );
                std::thread::sleep(RECONNECT_DELAY);
                continue;
            }
            Err(error) => {
                return Err(format!(
                    "PCM {device} cannot open at {} Hz {}: {error}",
                    settings.rate,
                    settings.encoding.name()
                )
                .into());
            }
        };
        unavailable_reported = false;
        let Config {
            rate,
            period,
            buffer,
            encoding,
        } = config;
        let io = pcm.io_bytes();
        eprintln!(
            "PCM {device}: {rate} Hz {} stereo, {period} frames/period, {buffer} frames/buffer",
            encoding.name()
        );
        let lookback = Duration::from_secs_f64(period as f64 / f64::from(rate));
        let mut mono = vec![0.0; period];
        let mut stereo = vec![[0.0; 2]; period];
        let mut bytes = vec![0; period * encoding.frame_bytes()];
        if reopening {
            renderer.restart_pcm(Instant::now());
            output.reset();
        }
        let mut result = write_block(&pcm, &io, &bytes, encoding, &mut xruns);
        while result.is_ok() {
            if let Some(presets) = &mut presets {
                presets.service(&mut renderer.synth, &mut output);
            }
            output.render(
                &mut renderer,
                Instant::now() - lookback,
                &mut mono,
                &mut stereo,
            );
            encoding.stereo_frames(&stereo, &mut bytes);
            let previous_xruns = xruns;
            result = write_block(&pcm, &io, &bytes, encoding, &mut xruns);
            if xruns != previous_xruns {
                eprintln!("PCM xruns since launch: {xruns}");
            }
            if result.is_ok() {
                publish_monitor(
                    &mut publisher,
                    &renderer,
                    &output,
                    &midi_connected,
                    Some(config),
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
            publish_monitor(
                &mut publisher,
                &renderer,
                &output,
                &midi_connected,
                None,
                xruns,
            );
            std::thread::sleep(RECONNECT_DELAY);
        }
    }
}

fn simulated_note(sender: &mut MidiSender, at: Instant, kind: EventType, velocity: u8) {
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
    sender.send(at, midi_device::decode(&event, 0).unwrap());
}

fn simulate(options: Options<'_>) -> Result<(), Box<dyn Error>> {
    let settings = options.settings;
    let mut output = OutputStage::new(
        settings.rate,
        options.output.apply(OutputParameters::default()),
    )?;
    let (pcm, config) = pcm_output::open("null", settings)?;
    let Config {
        rate,
        period,
        encoding,
        ..
    } = config;
    let io = pcm.io_bytes();
    let mut xruns = 0;

    let offset =
        |frame| Duration::from_nanos((frame as u64 * 1_000_000_000).div_ceil(u64::from(rate)));
    let scale = |frames: usize| (frames * rate as usize).div_ceil(48_000);
    let attack_at = scale(32);
    let release_at = scale(400);
    let fade = scale(240);
    let mut pcm_bytes = vec![0; period * encoding.frame_bytes()];
    let mut stereo_frames = vec![[0.0; 2]; period];

    for release in [EventType::Noteoff, EventType::Noteon] {
        output.reset();
        let (mut renderer, mut sender) = Renderer::new(rate);
        let start = Instant::now();
        simulated_note(
            &mut sender,
            start + offset(attack_at),
            EventType::Noteon,
            127,
        );
        simulated_note(&mut sender, start + offset(release_at), release, 0);
        let frames = scale(768).div_ceil(period) * period;
        let mut mono = vec![0.0; frames];
        for (index, block) in mono.chunks_exact_mut(period).enumerate() {
            output.render(
                &mut renderer,
                start + offset(index * period),
                block,
                &mut stereo_frames,
            );
            encoding.stereo_frames(&stereo_frames, &mut pcm_bytes);
            write_block(&pcm, &io, &pcm_bytes, encoding, &mut xruns)?;
        }
        let quiet_at = release_at + fade - 1;
        if mono[..=attack_at].iter().any(|&sample| sample != 0.0)
            || mono[attack_at + 1] == 0.0
            || mono[quiet_at - 1] == 0.0
            || mono[quiet_at..].iter().any(|&sample| sample != 0.0)
        {
            return Err("unexpected MIDI onset or release timing".into());
        }
    }

    let (mut renderer, mut sender) = Renderer::new(rate);
    let start = Instant::now();
    simulated_note(&mut sender, start, EventType::Noteon, 127);
    let mut mono = vec![0.0; scale(512)];
    output.reset();
    stereo_frames.resize(mono.len(), [0.0; 2]);
    pcm_bytes.resize(mono.len() * encoding.frame_bytes(), 0);
    output.render(&mut renderer, start, &mut mono, &mut stereo_frames);
    for _ in 0..QUEUE_CAPACITY {
        simulated_note(&mut sender, start, EventType::Noteon, 127);
    }
    simulated_note(&mut sender, start, EventType::Noteoff, 0);
    output.render(&mut renderer, start, &mut mono, &mut stereo_frames);
    if !mono[..fade - 1].iter().any(|&sample| sample != 0.0)
        || mono[fade - 1..].iter().any(|&sample| sample != 0.0)
    {
        return Err("queue overflow did not release the active note".into());
    }
    encoding.stereo_frames(&stereo_frames, &mut pcm_bytes);
    write_block(&pcm, &io, &pcm_bytes, encoding, &mut xruns)?;
    simulated_note(&mut sender, start, EventType::Noteon, 127);
    output.render(&mut renderer, start, &mut mono, &mut stereo_frames);
    if !mono.iter().any(|&sample| sample != 0.0) {
        return Err("MIDI input did not resume after queue overflow".into());
    }
    encoding.stereo_frames(&stereo_frames, &mut pcm_bytes);
    write_block(&pcm, &io, &pcm_bytes, encoding, &mut xruns)?;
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
        midi_device::decode(&gain_change, 0).ok_or("gain CC was not decoded")?,
    );
    output.render(&mut renderer, start, &mut mono, &mut stereo_frames);
    let peak = |samples: &[f32]| {
        samples
            .iter()
            .map(|sample| sample.abs())
            .fold(0.0, f32::max)
    };
    if peak(&mono[..scale(16)]) < 0.03 || !(0.00003..=0.0003).contains(&peak(&mono[scale(480)..])) {
        return Err("gain CC did not ramp to -60 dB".into());
    }
    encoding.stereo_frames(&stereo_frames, &mut pcm_bytes);
    write_block(&pcm, &io, &pcm_bytes, encoding, &mut xruns)?;
    pcm.drain()?;
    println!(
        "ALSA null: {rate} Hz {} stereo, {period} frames/period; MIDI onset, release, queue overflow, and gain CC verified.",
        encoding.name()
    );
    Ok(())
}

const USAGE: &str = "usage: synth <MIDI client:port> <PCM device> or synth --midi-names CLIENT PORT <PCM device> [--preset PATH] [--monitor] [--sample-rate HZ] [--pcm-format s16|s24|s32] [--period-frames N] [--midi-channel N] [--pan VALUE] [--mix-gain-db DB] [--delay-ms MS] [--delay-feedback VALUE] [--delay-mix VALUE] | synth --list-devices | synth --probe-pcm hw:DEVICE | synth --simulate [PCM and effects options] | synth --save-preset PATH [SOURCE]";

#[derive(Default)]
struct Options<'a> {
    settings: Settings,
    preset_path: Option<&'a Path>,
    monitor: bool,
    midi_channel: Option<u8>,
    output: OutputOverrides,
}

fn parse_options(args: &[String], simulation: bool) -> Result<Options<'_>, Box<dyn Error>> {
    let mut options = Options::default();
    let mut sample_rate = None;
    let mut encoding = None;
    let (mut pan, mut gain, mut delay_time, mut feedback, mut mix) = (None, None, None, None, None);
    let mut args = args.iter();
    while let Some(option) = args.next() {
        match option.as_str() {
            "--monitor" if !simulation && !options.monitor => options.monitor = true,
            "--preset" if !simulation && options.preset_path.is_none() => {
                options.preset_path = Some(Path::new(args.next().ok_or(USAGE)?));
            }
            "--midi-channel" if !simulation && options.midi_channel.is_none() => {
                let channel = args.next().ok_or(USAGE)?.parse::<u8>()?;
                if !(1..=16).contains(&channel) {
                    return Err("MIDI channel must be between 1 and 16".into());
                }
                options.midi_channel = Some(channel - 1);
            }
            "--sample-rate" if sample_rate.is_none() => {
                let rate = args.next().ok_or(USAGE)?.parse()?;
                if !RATES.contains(&rate) {
                    return Err(format!(
                        "unsupported sample rate {rate}; supported rates: {RATES:?}"
                    )
                    .into());
                }
                sample_rate = Some(rate);
            }
            "--pcm-format" if encoding.is_none() => {
                encoding = Some(
                    Encoding::parse(args.next().ok_or(USAGE)?)
                        .ok_or("PCM format must be s16, s24, or s32")?,
                );
            }
            "--pan" if pan.is_none() => pan = Some(args.next().ok_or(USAGE)?.parse()?),
            "--mix-gain-db" if gain.is_none() => gain = Some(args.next().ok_or(USAGE)?.parse()?),
            "--delay-ms" if delay_time.is_none() => {
                delay_time = Some(args.next().ok_or(USAGE)?.parse()?)
            }
            "--delay-feedback" if feedback.is_none() => {
                feedback = Some(args.next().ok_or(USAGE)?.parse()?)
            }
            "--delay-mix" if mix.is_none() => mix = Some(args.next().ok_or(USAGE)?.parse()?),
            "--period-frames" if options.settings.period_override.is_none() => {
                let frames = args.next().ok_or(USAGE)?.parse()?;
                if !(32..=8192).contains(&frames) {
                    return Err("period must be between 32 and 8192 frames".into());
                }
                options.settings.period_override = Some(frames);
            }
            _ => return Err(USAGE.into()),
        }
    }
    options.settings.rate = sample_rate.unwrap_or(options.settings.rate);
    options.settings.encoding = encoding.unwrap_or(options.settings.encoding);
    if delay_time.is_none()
        && options.preset_path.is_none()
        && (feedback.is_some() || mix.is_some())
    {
        return Err("--delay-feedback and --delay-mix require --delay-ms or --preset".into());
    }
    options.output = OutputOverrides {
        pan,
        gain,
        delay_time,
        feedback,
        mix,
    };
    Ok(options)
}

fn list_devices() -> Result<(), Box<dyn Error>> {
    let (midi, midi_error) = match midi_device::inputs() {
        Ok(ports) => (ports, None),
        Err(error) => (Vec::new(), Some(error.to_string())),
    };
    let (playback, pcm_error) = match pcm_output::playback_devices() {
        Ok(devices) => (devices, None),
        Err(error) => (Vec::new(), Some(error.to_string())),
    };
    let inventory = serde_json::json!({
        "midi_inputs": midi,
        "pcm_playback": playback,
        "midi_error": midi_error,
        "pcm_error": pcm_error,
    });
    println!("{}", serde_json::to_string_pretty(&inventory)?);
    Ok(())
}

pub fn run() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [mode] if mode == "--list-devices" => list_devices(),
        [mode, device] if mode == "--probe-pcm" => {
            println!(
                "{}",
                serde_json::to_string_pretty(&pcm_output::probe_playback(device)?)?
            );
            Ok(())
        }
        [mode, options @ ..] if mode == "--simulate" => simulate(parse_options(options, true)?),
        [mode, destination] if mode == "--save-preset" => {
            preset::save_patch(Path::new(destination), Patch::default()).map(drop)?;
            Ok(())
        }
        [mode, destination, source] if mode == "--save-preset" => {
            let patch = preset::decode_patch(&preset::read(Path::new(source))?)?;
            preset::save_patch(Path::new(destination), patch).map(drop)?;
            Ok(())
        }
        [mode, client, port, device, options @ ..] if mode == "--midi-names" => {
            let source = InputSelector::Named(InputName {
                client: client.clone(),
                port: port.clone(),
            });
            play(source, device, parse_options(options, false)?)
        }
        [source, device, options @ ..] if !source.starts_with('-') => {
            let source =
                InputSelector::address(source).ok_or("expected numeric MIDI client:port")?;
            play(source, device, parse_options(options, false)?)
        }
        _ => Err(USAGE.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use raspberry_pi_synth::hardware::pcm::{DEFAULT_RATE, write_pcm};
    use raspberry_pi_synth::{Parameters, Waveform};

    #[test]
    fn parses_native_pcm_options_and_rejects_unsupported_rates() {
        let args = [
            "--monitor",
            "--sample-rate",
            "384000",
            "--pcm-format",
            "s24",
            "--period-frames",
            "2048",
        ]
        .map(String::from);
        let options = parse_options(&args, false).unwrap();
        assert!(options.monitor);
        assert_eq!(options.settings.rate, 384_000);
        assert_eq!(options.settings.encoding, Encoding::S24);
        assert_eq!(options.settings.period_override, Some(2048));
        assert!(parse_options(&["--sample-rate".into(), "384001".into()], false).is_err());
    }

    #[test]
    fn xrun_is_counted_and_unwritten_frames_are_retried() {
        let mut xruns = 0;
        let mut calls = 0;
        let mut recoveries = 0;
        let samples = [1, 1, 2, 2, 3, 3];
        write_pcm(
            &samples,
            2,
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
            2,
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
        let (mut renderer, _) = Renderer::new(DEFAULT_RATE);
        let changed = Parameters {
            waveform: Waveform::Saw,
            gain_db: -12.0,
            ..renderer.synth.parameters()
        };
        preset::save(&path, changed).unwrap();
        let parameters = changed_preset(&mut previous, preset::read(&path).unwrap())
            .unwrap()
            .unwrap();
        assert!(renderer.synth.set_parameters(parameters.parameters));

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
        let (mut renderer, mut sender) = Renderer::new(DEFAULT_RATE);
        let start = Instant::now();
        let mut mono = [0.0; 512];
        let encoding = Encoding::S16;
        let mut stereo = vec![0; mono.len() * encoding.frame_bytes()];
        let parameters = Parameters {
            gain_db: -6.0,
            ..renderer.synth.parameters()
        };
        assert!(renderer.synth.set_parameters(parameters));

        simulated_note(&mut sender, start, EventType::Noteon, 127);
        renderer.render(start, &mut mono);
        assert!(mono.iter().any(|&sample| sample != 0.0));

        sender.send(start, Message::InputReset);
        renderer.render(start, &mut mono);
        assert!(mono[..239].iter().any(|&sample| sample != 0.0));
        assert!(mono[239..].iter().all(|&sample| sample == 0.0));

        simulated_note(&mut sender, start, EventType::Noteon, 127);
        renderer.render(start, &mut mono);
        assert!(mono.iter().any(|&sample| sample != 0.0));
        simulated_note(&mut sender, start, EventType::Noteon, 127);

        let mut xruns = 0;
        for reopened in [false, true] {
            let (pcm, _) = pcm_output::open("null", Settings::default()).unwrap();
            let io = pcm.io_bytes();
            if reopened {
                let now = start + Duration::from_millis(20);
                renderer.restart_pcm(now);
                renderer.render(now, &mut mono);
                assert!(mono.iter().all(|&sample| sample == 0.0));
                assert_eq!(renderer.synth.parameters(), parameters);
                encoding.stereo(&mono, &mut stereo);
                write_block(&pcm, &io, &stereo, encoding, &mut xruns).unwrap();
                simulated_note(&mut sender, now, EventType::Noteon, 127);
                renderer.render(now, &mut mono);
                assert!(mono.iter().any(|&sample| sample != 0.0));
            }
            encoding.stereo(&mono, &mut stereo);
            write_block(&pcm, &io, &stereo, encoding, &mut xruns).unwrap();
            pcm.drain().unwrap();
        }
        assert_eq!(xruns, 0);
    }
}
