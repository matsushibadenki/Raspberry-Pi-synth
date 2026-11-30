use std::error::Error;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use alsa::Direction;
use alsa::poll::{self, Descriptors, Flags};
use alsa::seq::{Connect, EvCtrl, EvNote, Event, EventType};
use raspberry_pi_synth::PolySynth;
use raspberry_pi_synth::audio::{LinearGain, MixStrip, StereoFrame};
use raspberry_pi_synth::effects::{self, DimensionChorus, EffectRack, SkyReverb, StereoDelay};
use raspberry_pi_synth::hardware::midi::{
    self as midi_device, Connection, InputName, InputSelector,
};
use raspberry_pi_synth::hardware::pcm::{
    self as pcm_output, Config, Encoding, RATES, Settings, device_unavailable, write_block,
};
use raspberry_pi_synth::hardware::ump as ump_device;
use raspberry_pi_synth::instruments::{InstrumentKind, StereoInstrument};
use raspberry_pi_synth::midi::{ControlValue, Message};
use raspberry_pi_synth::preset::{self, OutputParameters, Patch, ProgramAddress};
use raspberry_pi_synth::sampler::{Bank, Clip};
use raspberry_pi_synth::ump::RouteAddress;
use rtrb::{Consumer, Producer, RingBuffer};

use crate::bank_reload::LiveProgramBanks;
use crate::effect_reload::{
    Generation, GraphLoader, GraphMutation, GraphSave, GraphWriteOutcome, ProgramCatalog,
};
use crate::monitor::{
    self, CommandResult, EffectAction, EffectCommands, EngineState, Publisher, RouteStatus, Status,
};

const QUEUE_CAPACITY: usize = 256;
const MULTI_ROUTE_QUEUE_CAPACITY: usize = 1024;
const ROUTE_COUNT: usize = RouteAddress::COUNT;
const UNMAPPED_ROUTE: u16 = u16::MAX;
const RECONNECT_DELAY: Duration = Duration::from_secs(1);

struct TimedMessage {
    at: Instant,
    route: u16,
    message: Message,
}

struct MidiSender {
    queue: Producer<TimedMessage>,
    overflow: Arc<AtomicBool>,
}

impl MidiSender {
    fn send(&mut self, at: Instant, message: Message) {
        self.send_routed(at, 0, message);
    }

    fn send_routed(&mut self, at: Instant, route: u16, message: Message) {
        // Resume accepting events after the consumer drains and resets.
        if !self.overflow.load(Ordering::Acquire)
            && self
                .queue
                .push(TimedMessage { at, route, message })
                .is_err()
        {
            self.overflow.store(true, Ordering::Release);
        }
    }
}

struct Route {
    address: RouteAddress,
    synth: PolySynth,
    instrument: Option<StereoInstrument>,
    output: OutputStage,
    cursor: usize,
    pending_bank: u16,
    selected_bank: u16,
    active_program: Option<ProgramAddress>,
    graph_save_held: [bool; 2],
    graph_program: ProgramAddress,
    effect_bank: u16,
    effect_cc_bank: u16,
    graph_saves: [Option<GraphSave>; 2],
}

impl Route {
    fn new(
        address: RouteAddress,
        rate: u32,
        patch: Patch,
        sound: SoundOptions<'_>,
    ) -> Result<Self, Box<dyn Error>> {
        let mut synth = match sound.instrument {
            InstrumentKind::Analog => PolySynth::new_analog(rate),
            _ => PolySynth::new(rate),
        }
        .ok_or("invalid sample rate")?;
        let instrument = match sound.instrument {
            InstrumentKind::Basic | InstrumentKind::Analog => None,
            InstrumentKind::Sampler => Some(
                StereoInstrument::new_sampler(
                    Arc::clone(sound.sampler_bank.ok_or("sampler bank required")?),
                    rate,
                )
                .ok_or("unsupported sampler sample rate")?,
            ),
            kind => Some(
                StereoInstrument::new(kind, rate).ok_or("unsupported instrument sample rate")?,
            ),
        };
        synth.set_parameters(patch.parameters);
        Ok(Self {
            address,
            synth,
            instrument,
            output: OutputStage::new(rate, patch.output, sound)?,
            cursor: 0,
            pending_bank: 0,
            selected_bank: 0,
            active_program: None,
            graph_save_held: [false; 2],
            graph_program: ProgramAddress {
                bank: 0,
                program: 0,
            },
            effect_bank: 0,
            effect_cc_bank: 0,
            graph_saves: [None; 2],
        })
    }

    fn apply(&mut self, message: Message, programs: &mut Option<LiveProgramBanks>) {
        match message {
            Message::ControlChange { number: 0, value } => {
                self.pending_bank = (self.pending_bank & 0x7f) | (u16::from(value) << 7);
            }
            Message::ControlChange { number: 32, value } => {
                self.pending_bank = (self.pending_bank & !0x7f) | u16::from(value);
            }
            Message::ProgramChange(program) | Message::Midi2ProgramChange { program, .. } => {
                let bank = match message {
                    Message::Midi2ProgramChange { bank, .. } => bank.unwrap_or(self.selected_bank),
                    _ => self.pending_bank,
                };
                let address = ProgramAddress { bank, program };
                let effect_bank = match message {
                    Message::Midi2ProgramChange { bank: None, .. } => self.effect_bank,
                    _ => bank,
                };
                self.effect_bank = effect_bank;
                self.select_effect_program(ProgramAddress {
                    bank: effect_bank,
                    program,
                });
                if let Some(patch) = programs.as_mut().and_then(|banks| banks.get(address)) {
                    self.synth.set_parameters(patch.parameters);
                    self.output.set(patch.output);
                    self.selected_bank = bank;
                    if let Message::Midi2ProgramChange { bank: Some(_), .. } = message {
                        self.pending_bank = bank;
                    }
                    self.active_program = Some(address);
                }
            }
            Message::InputReset => {
                self.graph_save_held.fill(false);
                self.pending_bank = self.selected_bank;
                if let Some(rack) = &mut self.output.rack {
                    rack.release_controls();
                }
                self.apply_instrument_midi(message);
            }
            Message::ControlChange {
                number: number @ 114..=116,
                value,
            } => {
                self.apply_effect_selector(number, ControlValue::Midi1(value));
            }
            Message::Midi2ControlChange {
                number: number @ 114..=116,
                value,
            } => {
                self.apply_effect_selector(number, ControlValue::Midi2(value));
            }
            Message::ControlChange {
                number: number @ (10 | 11 | 16..=31 | 85..=87 | 91 | 93 | 102..=111),
                value,
            } => {
                self.output
                    .apply_control(number, ControlValue::Midi1(value));
            }
            Message::Midi2ControlChange {
                number: number @ (10 | 11 | 16..=31 | 85..=87 | 91 | 93 | 102..=111),
                value,
            } => {
                self.output
                    .apply_control(number, ControlValue::Midi2(value));
            }
            message => self.apply_instrument_midi(message),
        }
    }

    fn apply_effect_selector(&mut self, number: u8, value: ControlValue) {
        let value = value.selector();
        match number {
            114 => self.effect_cc_bank = (self.effect_cc_bank & 0x7f) | (u16::from(value) << 7),
            115 => self.effect_cc_bank = (self.effect_cc_bank & !0x7f) | u16::from(value),
            116 => self.select_effect_program(ProgramAddress {
                bank: self.effect_cc_bank,
                program: value,
            }),
            _ => unreachable!("effect-only selector"),
        }
    }

    fn select_effect_program(&mut self, address: ProgramAddress) {
        self.graph_program = address;
        if let Some(rack) = &mut self.output.rack {
            rack.select_program(address);
        }
    }

    fn request_graph_save(&mut self, number: u8, value: ControlValue, revision: u64) {
        let on = value.is_on();
        if std::mem::replace(&mut self.graph_save_held[usize::from(number - 112)], on) || !on {
            return;
        }
        if let Some(rack) = &self.output.rack {
            self.graph_saves[usize::from(number - 112)] = Some(GraphSave {
                revision,
                address: self.address,
                operation: GraphMutation::Save {
                    controls: if number == 113 {
                        rack.program_snapshot()
                    } else {
                        rack.controls()
                    },
                    program: (number == 113).then_some(self.graph_program),
                },
                command_id: None,
            });
        }
    }

    fn apply_instrument_midi(&mut self, message: Message) {
        match &mut self.instrument {
            Some(instrument) => {
                if matches!(
                    message,
                    Message::ControlChange { number: 7, .. }
                        | Message::Midi2ControlChange { number: 7, .. }
                ) {
                    self.synth.apply_midi(message);
                }
                instrument.apply_midi(message);
            }
            None => self.synth.apply_midi(message),
        }
    }

    fn active_voice_count(&self) -> usize {
        self.instrument.as_ref().map_or_else(
            || self.synth.active_voice_count(),
            StereoInstrument::active_voice_count,
        )
    }

    fn render_to(
        &mut self,
        frame: usize,
        mono: &mut [f32],
        scratch: &mut [StereoFrame],
        mix: &mut [StereoFrame],
    ) {
        if frame <= self.cursor {
            return;
        }
        let range = self.cursor..frame;
        self.cursor = frame;
        if let Some(instrument) = &mut self.instrument {
            let output = &mut scratch[range.clone()];
            instrument.render(output);
            self.output
                .process_stereo(output, self.synth.parameters().gain_db);
            Self::mix_stereo(output, &mut mix[range]);
            return;
        }
        let has_audio = self.synth.has_audio();
        if !has_audio {
            self.synth.advance_silence(range.len());
            if !self.output.delay.has_tail()
                && self.output.chorus.is_none()
                && self.output.reverb.is_none()
                && self
                    .output
                    .tail
                    .as_ref()
                    .is_none_or(|rack| !rack.has_tail())
                && self.output.graph_transition.is_none()
                && self
                    .output
                    .rack
                    .as_ref()
                    .is_none_or(EffectRack::is_passthrough)
            {
                self.output.last_frame = [0.0; 2];
                self.output.strip.advance_silence(range.len());
                self.output.delay.advance_silence(range.len());
                return;
            }
        }
        let input = &mut mono[range.clone()];
        let output = &mut scratch[range.clone()];
        if has_audio {
            self.synth.render(input);
        } else {
            input.fill(0.0);
        }
        self.output.process(input, output);
        Self::mix_stereo(output, &mut mix[range]);
    }

    fn mix_stereo(source: &[StereoFrame], mix: &mut [StereoFrame]) {
        for (mixed, rendered) in mix.iter_mut().zip(source) {
            mixed[0] += rendered[0];
            mixed[1] += rendered[1];
        }
    }

    fn patch(&self) -> Patch {
        Patch {
            parameters: self.synth.parameters(),
            output: self.output.parameters,
        }
    }
}

#[derive(Clone, Copy, Default)]
struct SoundOptions<'a> {
    sampler_bank: Option<&'a Arc<Bank>>,
    instrument: InstrumentKind,
    chorus_mix: Option<f64>,
    reverb_mix: Option<f64>,
}

struct Renderer {
    queue: Consumer<TimedMessage>,
    overflow: Arc<AtomicBool>,
    pending: Option<TimedMessage>,
    routes: Vec<Route>,
    sample_rate: u32,
    queue_capacity: usize,
    accept_after: Option<Instant>,
    programs: Option<LiveProgramBanks>,
    graph_loader: Option<GraphLoader>,
    retiring_graphs: Option<Generation>,
    graph_revision: u64,
    monitor_effects: Option<EffectCommands>,
}

impl Renderer {
    fn build(
        sample_rate: u32,
        addresses: &[RouteAddress],
        patch: Patch,
        sound: SoundOptions<'_>,
    ) -> Result<(Self, MidiSender), Box<dyn Error>> {
        let routes = addresses
            .iter()
            .map(|&address| Route::new(address, sample_rate, patch, sound))
            .collect::<Result<Vec<_>, _>>()?;
        let queue_capacity = if routes.len() > 1 {
            MULTI_ROUTE_QUEUE_CAPACITY
        } else {
            QUEUE_CAPACITY
        };
        let (producer, consumer) = RingBuffer::new(queue_capacity);
        let overflow = Arc::new(AtomicBool::new(false));
        Ok((
            Self {
                queue: consumer,
                overflow: Arc::clone(&overflow),
                pending: None,
                routes,
                sample_rate,
                queue_capacity,
                accept_after: None,
                programs: None,
                graph_loader: None,
                retiring_graphs: None,
                graph_revision: 0,
                monitor_effects: None,
            },
            MidiSender {
                queue: producer,
                overflow,
            },
        ))
    }

    #[cfg(test)]
    fn new(sample_rate: u32) -> (Self, MidiSender) {
        Self::build(
            sample_rate,
            &[RouteAddress::DEFAULT],
            Patch::default(),
            SoundOptions::default(),
        )
        .unwrap()
    }

    fn install_graphs(&mut self, graphs: &mut Generation) {
        self.graph_revision = graphs.revision;
        for (route, rack) in self.routes.iter_mut().zip(&mut graphs.racks) {
            let output = &mut route.output;
            if let (Some(next), Some(previous)) = (rack.as_mut(), output.rack.as_mut()) {
                if next.inherit(previous, self.sample_rate) {
                    output.graph_transition = Some(GraphTransition {
                        previous: output.last_frame,
                        correction: [0.0; 2],
                        remaining: self.sample_rate.div_ceil(200),
                        starting: true,
                    });
                }
            }
            std::mem::swap(&mut output.rack, rack);
            if rack.as_ref().is_some_and(EffectRack::has_tail) {
                std::mem::swap(&mut output.tail, rack);
            }
        }
    }

    fn service_graphs(&mut self) {
        let Some(loader) = &mut self.graph_loader else {
            return;
        };
        if let Ok(result) = loader.saved_programs.pop() {
            let saved = result.save;
            let mut response = match (result.outcome, saved.operation) {
                (GraphWriteOutcome::Missing, _) => CommandResult::ProgramMissing,
                (GraphWriteOutcome::Conflict, _) => CommandResult::TransferConflict,
                (GraphWriteOutcome::Transferred(_), _) => CommandResult::TransferSuperseded,
                (GraphWriteOutcome::Written, GraphMutation::Delete(_)) => {
                    CommandResult::DeleteSuperseded
                }
                (GraphWriteOutcome::Written, _) => CommandResult::SaveSuperseded,
                (GraphWriteOutcome::Failed, GraphMutation::Delete(_)) => {
                    CommandResult::DeleteFailed
                }
                (GraphWriteOutcome::Failed, GraphMutation::Transfer(_)) => {
                    CommandResult::TransferFailed
                }
                (GraphWriteOutcome::Failed, _) => CommandResult::SaveFailed,
            };
            if saved.revision == self.graph_revision {
                let source = self.routes.iter().position(|route| {
                    route.address == saved.address && route.output.rack.is_some()
                });
                match (source, result.outcome, saved.operation) {
                    (
                        Some(source),
                        GraphWriteOutcome::Written,
                        GraphMutation::Save {
                            controls,
                            program: Some(program),
                        },
                    ) => {
                        self.routes[source]
                            .output
                            .rack
                            .as_mut()
                            .unwrap()
                            .register_program(program, controls);
                        response = CommandResult::Saved;
                    }
                    (Some(source), GraphWriteOutcome::Written, GraphMutation::Delete(program)) => {
                        self.routes[source]
                            .output
                            .rack
                            .as_mut()
                            .unwrap()
                            .remove_program(program);
                        response = CommandResult::Deleted;
                    }
                    (
                        Some(source),
                        GraphWriteOutcome::Transferred(controls),
                        GraphMutation::Transfer(transfer),
                    ) => {
                        let (target, program) = transfer.destination;
                        if let Some(destination) = self.routes.iter().position(|route| {
                            route.address == target && route.output.rack.is_some()
                        }) {
                            if transfer.moving {
                                self.routes[source]
                                    .output
                                    .rack
                                    .as_mut()
                                    .unwrap()
                                    .remove_program(transfer.source);
                            }
                            self.routes[destination]
                                .output
                                .rack
                                .as_mut()
                                .unwrap()
                                .register_program(program, controls);
                            response = if transfer.moving {
                                CommandResult::Moved
                            } else {
                                CommandResult::Copied
                            };
                        }
                    }
                    _ => {}
                }
            }
            if let (Some(commands), Some(id)) = (&mut self.monitor_effects, saved.command_id) {
                commands.complete(id, response);
            }
        }
        if self.retiring_graphs.is_none() && !loader.retired.is_full() {
            if let Ok(mut next) = loader.updates.pop() {
                self.install_graphs(&mut next);
                self.retiring_graphs = Some(next);
            }
        }
        if let Some(retiring) = &mut self.retiring_graphs {
            for (route, old) in self.routes.iter_mut().zip(&mut retiring.racks) {
                if route
                    .output
                    .tail
                    .as_ref()
                    .is_some_and(|rack| !rack.has_tail())
                {
                    std::mem::swap(&mut route.output.tail, old);
                }
            }
            if self.routes.iter().all(|route| route.output.tail.is_none()) {
                let loader = self.graph_loader.as_mut().expect("graph loader");
                let retired = self.retiring_graphs.take().expect("retiring graph");
                if let Err(error) = loader.retired.push(retired) {
                    unreachable!("reserved graph retirement slot: {error}");
                }
            }
        }
    }

    fn restart_pcm(&mut self, now: Instant) {
        for route in &mut self.routes {
            route.synth.reset_voices();
            if let Some(instrument) = &mut route.instrument {
                instrument.reset();
            }
            route.output.reset();
        }
        self.accept_after = Some(now);
    }

    #[cfg(test)]
    fn render(&mut self, start: Instant, mono: &mut [f32]) {
        let mut scratch = vec![[0.0; 2]; mono.len()];
        let mut mix = vec![[0.0; 2]; mono.len()];
        self.render_stereo(start, mono, &mut scratch, &mut mix);
    }

    fn render_stereo(
        &mut self,
        start: Instant,
        mono: &mut [f32],
        scratch: &mut [StereoFrame],
        mix: &mut [StereoFrame],
    ) {
        if let Some(programs) = &mut self.programs {
            programs.refresh();
        }
        if self.overflow.load(Ordering::Acquire) {
            self.pending = None;
            for _ in 0..self.queue_capacity {
                if self.queue.pop().is_err() {
                    break;
                }
            }
            for route in &mut self.routes {
                route.apply(Message::InputReset, &mut self.programs);
            }
            self.overflow.store(false, Ordering::Release);
        }

        self.service_graphs();
        if let Some(commands) = &mut self.monitor_effects {
            commands.service(|id, address, action| {
                if let EffectAction::Transfer(transfer) = action {
                    let Some(route) = self
                        .routes
                        .iter()
                        .find(|route| route.address == transfer.destination.0)
                    else {
                        return Some(CommandResult::RouteMissing);
                    };
                    if route.output.rack.is_none() {
                        return Some(CommandResult::GraphMissing);
                    }
                }

                let Some(route) = self
                    .routes
                    .iter_mut()
                    .find(|route| route.address == address)
                else {
                    return Some(CommandResult::RouteMissing);
                };
                let Some(rack) = &mut route.output.rack else {
                    return Some(CommandResult::GraphMissing);
                };
                Some(match action {
                    EffectAction::Save(_) | EffectAction::Delete(_) | EffectAction::Transfer(_) => {
                        let busy = match action {
                            EffectAction::Save(_) => CommandResult::SaveBusy,
                            EffectAction::Delete(_) => CommandResult::DeleteBusy,
                            _ => CommandResult::TransferBusy,
                        };
                        let Some(loader) = &mut self.graph_loader else {
                            return Some(CommandResult::GraphMissing);
                        };
                        if loader.saves.is_abandoned() || loader.saves.is_full() {
                            return Some(busy);
                        }
                        let operation = match action {
                            EffectAction::Save(program) => GraphMutation::Save {
                                controls: rack.program_snapshot(),
                                program: Some(program),
                            },
                            EffectAction::Delete(program) => GraphMutation::Delete(program),
                            EffectAction::Transfer(transfer) => GraphMutation::Transfer(transfer),
                            _ => unreachable!("graph write command"),
                        };
                        let save = GraphSave {
                            revision: self.graph_revision,
                            address,
                            operation,
                            command_id: Some(id),
                        };
                        return if loader.saves.push(save).is_ok() {
                            None
                        } else {
                            Some(busy)
                        };
                    }
                    EffectAction::Recall(program) => {
                        if rack.select_program(program) {
                            route.graph_program = program;
                            CommandResult::Applied
                        } else {
                            CommandResult::ProgramMissing
                        }
                    }
                    EffectAction::Edit(edit) => match rack.edit(edit) {
                        Ok(()) => CommandResult::Applied,
                        Err(effects::EffectEditError::NodeMissing) => CommandResult::NodeMissing,
                        Err(effects::EffectEditError::InvalidParameter) => {
                            CommandResult::InvalidParameter
                        }
                    },
                })
            });
        }
        mix.fill([0.0; 2]);
        if self.routes.len() == 1 {
            mono.fill(0.0);
        }
        for route in &mut self.routes {
            route.cursor = 0;
        }
        let frames = mix.len();
        // Input is drained once. Other routes do not split at this route's events.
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
            let frame = frame as usize;
            if event.message == Message::InputReset {
                for route in &mut self.routes {
                    route.render_to(frame, mono, scratch, mix);
                    route.apply(event.message, &mut self.programs);
                }
            } else if let Some(route) = self.routes.get_mut(usize::from(event.route)) {
                route.render_to(frame, mono, scratch, mix);
                match event.message {
                    Message::ControlChange {
                        number: number @ (112 | 113),
                        value,
                    } => {
                        route.request_graph_save(
                            number,
                            ControlValue::Midi1(value),
                            self.graph_revision,
                        );
                    }
                    Message::Midi2ControlChange {
                        number: number @ (112 | 113),
                        value,
                    } => {
                        route.request_graph_save(
                            number,
                            ControlValue::Midi2(value),
                            self.graph_revision,
                        );
                    }
                    message => route.apply(message, &mut self.programs),
                }
            }
        }
        for route in &mut self.routes {
            if let Some(loader) = &mut self.graph_loader {
                for pending in &mut route.graph_saves {
                    if let Some(save) = pending {
                        if loader.saves.push(*save).is_ok() {
                            *pending = None;
                        }
                    }
                }
            }
            route.render_to(frames, mono, scratch, mix);
        }
        effects::limit_peaks(mix);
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

fn read_ump(
    path: PathBuf,
    routes: [u16; ROUTE_COUNT],
    mut sender: MidiSender,
    connected: Arc<AtomicBool>,
) {
    let mut reported = false;
    loop {
        match ump_device::Input::open(&path, 0, 0) {
            Ok(mut input) => {
                connected.store(true, Ordering::Relaxed);
                eprintln!("UMP connected: {}", path.display());
                let result = input.receive_routed(|at, address, message| {
                    let route = routes[address.index()];
                    if route != UNMAPPED_ROUTE {
                        sender.send_routed(at, route, message);
                    }
                });
                connected.store(false, Ordering::Relaxed);
                sender.send(Instant::now(), Message::InputReset);
                if let Err(error) = result {
                    eprintln!(
                        "UMP input interrupted: {error}; waiting for {}",
                        path.display()
                    );
                }
                reported = true;
            }
            Err(error) if !reported => {
                eprintln!("Waiting for UMP {}: {error}", path.display());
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

    fn service(&mut self, renderer: &mut Renderer) {
        let route = &mut renderer.routes[0];
        if let Ok(patch) = self.updates.pop() {
            route.synth.set_parameters(patch.parameters);
            route.active_program = None;
            route.output.set(patch.output);
        }
        if self.save_requested.load(Ordering::Relaxed)
            && self.saves.slots() > 0
            && self.save_requested.swap(false, Ordering::Relaxed)
        {
            let patch = route.patch();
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
    midi_connected: &AtomicBool,
    pcm_config: Option<Config>,
    xruns: u64,
) {
    if let Some(publisher) = publisher {
        publisher.publish(Instant::now(), |routes| {
            let primary = &renderer.routes[0];
            let mut active_voices = 0;
            for route in &renderer.routes {
                let voices = if pcm_config.is_some() {
                    route.active_voice_count()
                } else {
                    0
                };
                active_voices += voices;
                routes.push(RouteStatus {
                    group: route.address.group(),
                    channel: route.address.channel() + 1,
                    active_voices: voices,
                    bank_number: route.active_program.map(|address| address.bank),
                    program_number: route.active_program.map(|address| address.program),
                    effects: route.output.rack.as_ref().map(EffectRack::status),
                });
            }
            let status = Status {
                engine_state: if pcm_config.is_some() {
                    EngineState::Running
                } else {
                    EngineState::WaitingForPcm
                },
                midi_connected: midi_connected.load(Ordering::Relaxed),
                pcm_connected: pcm_config.is_some(),
                active_voices,
                xruns,
                sample_rate_hz: pcm_config.map(|config| config.rate),
                period_frames: pcm_config.map(|config| config.period),
                pcm_format: pcm_config.map(|config| config.encoding.name()),
            };
            (
                status,
                primary.synth.parameters(),
                primary.output.parameters,
                primary.active_program,
            )
        });
    }
}

#[derive(Default)]
struct OutputOverrides {
    pan: Option<f64>,
    gain: Option<f64>,
    delay_time: Option<f64>,
    feedback: Option<f64>,
    mix: Option<f64>,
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

struct GraphTransition {
    previous: StereoFrame,
    correction: StereoFrame,
    remaining: u32,
    starting: bool,
}

struct OutputStage {
    strip: MixStrip,
    delay: StereoDelay,
    chorus: Option<DimensionChorus>,
    reverb: Option<SkyReverb>,
    rack: Option<EffectRack>,
    tail: Option<EffectRack>,
    graph_transition: Option<GraphTransition>,
    last_frame: StereoFrame,
    sample_rate: u32,
    instrument_gain: LinearGain,
    parameters: OutputParameters,
}

impl OutputStage {
    fn new(
        rate: u32,
        parameters: OutputParameters,
        sound: SoundOptions<'_>,
    ) -> Result<Self, Box<dyn Error>> {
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
            chorus: sound
                .chorus_mix
                .map(|mix| {
                    DimensionChorus::new(rate, mix).ok_or("chorus mix must be between 0 and 1")
                })
                .transpose()?,
            reverb: sound
                .reverb_mix
                .map(|mix| {
                    SkyReverb::new(rate, mix, 2.2).ok_or("reverb mix must be between 0 and 1")
                })
                .transpose()?,
            rack: None,
            tail: None,
            graph_transition: None,
            last_frame: [0.0; 2],
            sample_rate: rate,
            instrument_gain: LinearGain::new(rate),
            parameters,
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

    fn apply_control(&mut self, number: u8, value: ControlValue) {
        if let Some(rack) = &mut self.rack {
            rack.apply_control(number, value);
        }
        if matches!(number, 20..=31 | 85..=87 | 102..=111) {
            return;
        }
        let unit = value.unit();
        let mut parameters = self.parameters;
        match number {
            10 => parameters.mix.pan = value.bipolar(),
            11 => parameters.mix.gain_db = -60.0 + 60.0 * unit,
            16 => parameters.delay.time_ms = 1.0 + 1_999.0 * unit,
            17 => parameters.delay.feedback = 0.95 * unit,
            18 => parameters.delay.mix = unit,
            19 => parameters.delay_enabled = value.is_on(),
            91 => {
                if let Some(reverb) = &mut self.reverb {
                    reverb.set_mix(unit);
                }
                return;
            }
            93 => {
                if let Some(chorus) = &mut self.chorus {
                    chorus.set_mix(unit);
                }
                return;
            }
            _ => return,
        }
        self.set(parameters);
    }

    fn process(&mut self, mono: &[f32], stereo: &mut [StereoFrame]) {
        stereo.fill([0.0; 2]);
        self.strip.mix_mono(mono, stereo);
        self.process_effects(stereo);
    }

    fn process_stereo(&mut self, stereo: &mut [StereoFrame], gain_db: f64) {
        self.instrument_gain.apply(gain_db, stereo);
        self.strip.apply_stereo(stereo);
        self.process_effects(stereo);
    }

    fn process_effects(&mut self, stereo: &mut [StereoFrame]) {
        if let Some(chorus) = &mut self.chorus {
            chorus.process(stereo);
        }
        self.delay.process(stereo);
        if let Some(reverb) = &mut self.reverb {
            reverb.process(stereo);
        }
        if let Some(rack) = &mut self.rack {
            rack.process(stereo);
        }
        if let Some(tail) = &mut self.tail {
            tail.mix_tail(stereo, self.sample_rate);
        }
        if let (Some(first), Some(transition)) = (stereo.first(), &mut self.graph_transition) {
            if transition.starting {
                transition.correction =
                    std::array::from_fn(|ch| transition.previous[ch] - first[ch]);
                transition.starting = false;
            }
            let fade = self.sample_rate.div_ceil(200) as f32;
            let count = stereo.len().min(transition.remaining as usize);
            for frame in &mut stereo[..count] {
                let scale = transition.remaining as f32 / fade;
                for (sample, correction) in frame.iter_mut().zip(transition.correction) {
                    *sample += scale * correction;
                }
                transition.remaining -= 1;
            }
            if transition.remaining == 0 {
                self.graph_transition = None;
            }
        }
        if let (Some(last), Some(_)) = (stereo.last(), &self.rack) {
            self.last_frame = *last;
        }
    }

    fn reset(&mut self) {
        self.graph_transition = None;
        self.last_frame = [0.0; 2];
        if let Some(tail) = &mut self.tail {
            tail.stop_tail();
        }
        self.delay.clear();
        if let Some(chorus) = &mut self.chorus {
            chorus.reset();
        }
        if let Some(reverb) = &mut self.reverb {
            reverb.reset();
        }
        if let Some(rack) = &mut self.rack {
            rack.reset();
        }
    }
}

enum MidiSource {
    Sequencer(InputSelector),
    Ump(PathBuf),
}

fn play(source: MidiSource, device: &str, options: Options<'_>) -> Result<(), Box<dyn Error>> {
    let Options {
        settings,
        preset_path,
        monitor: enable_monitor,
        midi_channel,
        ump_group,
        ump_routes,
        program_bank,
        effect_graph,
        output,
        sound,
        sampler_manifest,
    } = options;
    if matches!(&source, MidiSource::Sequencer(_))
        && (ump_group.is_some() || !ump_routes.is_empty())
    {
        return Err("--ump-group and --ump-route require --ump".into());
    }
    if !ump_routes.is_empty() && (ump_group.is_some() || midi_channel.is_some()) {
        return Err("--ump-route cannot be combined with --ump-group or --midi-channel".into());
    }
    let channel = midi_channel.unwrap_or(0);
    let addresses = if ump_routes.is_empty() {
        vec![RouteAddress::new(ump_group.unwrap_or(0), channel).unwrap()]
    } else {
        ump_routes
    };
    let mut route_map = [UNMAPPED_ROUTE; ROUTE_COUNT];
    for (index, address) in addresses.iter().enumerate() {
        let slot = &mut route_map[address.index()];
        if *slot != UNMAPPED_ROUTE {
            return Err("duplicate UMP route".into());
        }
        *slot = index as u16;
    }
    let (patch, mut presets) = if let Some(path) = preset_path {
        let bytes = preset::read(path)?;
        let patch = preset::decode_patch(&bytes)?;
        (patch, Some(PresetLink::start(path.to_owned(), bytes)?))
    } else {
        (Patch::default(), None)
    };
    let patch = Patch {
        output: output.apply(patch.output),
        ..patch
    };
    let catalog_channel = (enable_monitor && effect_graph.is_some()).then(ProgramCatalog::channel);
    let catalog = catalog_channel.as_ref().map(|(catalog, _)| catalog.clone());
    let prepared_graph = effect_graph
        .map(|path| GraphLoader::start(path, settings.rate, &addresses, catalog_channel))
        .transpose()?;
    let sampler_bank = sampler_manifest.map(Bank::load).transpose()?.map(Arc::new);
    let sound = SoundOptions {
        sampler_bank: sampler_bank.as_ref(),
        ..sound
    };
    let (mut renderer, sender) = Renderer::build(settings.rate, &addresses, patch, sound)?;
    if let Some((loader, mut initial)) = prepared_graph {
        renderer.install_graphs(&mut initial);
        renderer.graph_loader = Some(loader);
    }
    renderer.programs = program_bank.map(LiveProgramBanks::start).transpose()?;
    let mut publisher = if enable_monitor {
        let preset_name = preset_path
            .and_then(Path::file_stem)
            .map(|name| name.to_string_lossy().into_owned());
        let (publisher, effects) = monitor::start(preset_name, catalog)?;
        renderer.monitor_effects = Some(effects);
        Some(publisher)
    } else {
        None
    };
    let midi_connected = Arc::new(AtomicBool::new(false));
    let input_status = Arc::clone(&midi_connected);
    std::thread::spawn(move || match source {
        MidiSource::Sequencer(source) => read_midi(source, channel, sender, input_status),
        MidiSource::Ump(path) => read_ump(path, route_map, sender, input_status),
    });

    let mut xruns = 0;
    let mut reopening = false;
    let mut unavailable_reported = false;
    loop {
        if let Some(programs) = &mut renderer.programs {
            programs.refresh();
        }
        if let Some(presets) = &mut presets {
            presets.service(&mut renderer);
        }
        let (pcm, config) = match pcm_output::open(device, settings) {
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
        let mut scratch = vec![[0.0; 2]; period];
        let mut bytes = vec![0; period * encoding.frame_bytes()];
        if reopening {
            renderer.restart_pcm(Instant::now());
        }
        let mut result = write_block(&pcm, &io, &bytes, encoding, &mut xruns);
        while result.is_ok() {
            if let Some(presets) = &mut presets {
                presets.service(&mut renderer);
            }
            renderer.render_stereo(
                Instant::now() - lookback,
                &mut mono,
                &mut scratch,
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
            publish_monitor(&mut publisher, &renderer, &midi_connected, None, xruns);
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
    let patch = Patch {
        output: options.output.apply(OutputParameters::default()),
        ..Patch::default()
    };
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
    let mut scratch = vec![[0.0; 2]; period];

    for release in [EventType::Noteoff, EventType::Noteon] {
        let (mut renderer, mut sender) = Renderer::build(
            rate,
            &[RouteAddress::DEFAULT],
            patch,
            SoundOptions::default(),
        )?;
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
            renderer.render_stereo(
                start + offset(index * period),
                block,
                &mut scratch,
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

    let (mut renderer, mut sender) = Renderer::build(
        rate,
        &[RouteAddress::DEFAULT],
        patch,
        SoundOptions::default(),
    )?;
    let start = Instant::now();
    simulated_note(&mut sender, start, EventType::Noteon, 127);
    let mut mono = vec![0.0; scale(512)];
    stereo_frames.resize(mono.len(), [0.0; 2]);
    scratch.resize(mono.len(), [0.0; 2]);
    pcm_bytes.resize(mono.len() * encoding.frame_bytes(), 0);
    renderer.render_stereo(start, &mut mono, &mut scratch, &mut stereo_frames);
    for _ in 0..QUEUE_CAPACITY {
        simulated_note(&mut sender, start, EventType::Noteon, 127);
    }
    simulated_note(&mut sender, start, EventType::Noteoff, 0);
    renderer.render_stereo(start, &mut mono, &mut scratch, &mut stereo_frames);
    if !mono[..fade - 1].iter().any(|&sample| sample != 0.0)
        || mono[fade - 1..].iter().any(|&sample| sample != 0.0)
    {
        return Err("queue overflow did not release the active note".into());
    }
    encoding.stereo_frames(&stereo_frames, &mut pcm_bytes);
    write_block(&pcm, &io, &pcm_bytes, encoding, &mut xruns)?;
    simulated_note(&mut sender, start, EventType::Noteon, 127);
    renderer.render_stereo(start, &mut mono, &mut scratch, &mut stereo_frames);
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
    renderer.render_stereo(start, &mut mono, &mut scratch, &mut stereo_frames);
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

const USAGE: &str = "usage: synth <MIDI client:port> <PCM device> or synth --midi-names CLIENT PORT <PCM device> or synth --ump ENDPOINT <PCM device> [--ump-group 0–15 | --ump-route GROUP:CHANNEL ...] [--instrument NAME] [--sample-bank JSON] [--chorus-mix VALUE] [--reverb-mix VALUE] [--preset PATH] [--program-bank DIRECTORY] [--effects-graph PATH] [--monitor] [--sample-rate HZ] [--pcm-format s16|s24|s32] [--period-frames N] [--midi-channel N] [--pan VALUE] [--mix-gain-db DB] [--delay-ms MS] [--delay-feedback VALUE] [--delay-mix VALUE] | synth --list-devices | synth --probe-pcm hw:DEVICE | synth --simulate [PCM and effects options] | synth --save-preset PATH [SOURCE] | synth --record-sample DEVICE OUTPUT.wav RATE CHANNELS FRAMES | synth --cut-sample INPUT.wav OUTPUT.wav START END [CROSSFADE_FRAMES] | synth --trim-sample INPUT.wav OUTPUT.wav START END";

#[derive(Default)]
struct Options<'a> {
    settings: Settings,
    preset_path: Option<&'a Path>,
    program_bank: Option<&'a Path>,
    effect_graph: Option<&'a Path>,
    monitor: bool,
    midi_channel: Option<u8>,
    ump_group: Option<u8>,
    ump_routes: Vec<RouteAddress>,
    output: OutputOverrides,
    sound: SoundOptions<'a>,
    sampler_manifest: Option<&'a Path>,
}

fn parse_options(args: &[String], simulation: bool) -> Result<Options<'_>, Box<dyn Error>> {
    let mut options = Options::default();
    let mut sample_rate = None;
    let mut encoding = None;
    let mut instrument = None;
    let (mut pan, mut gain, mut delay_time, mut feedback, mut mix) = (None, None, None, None, None);
    let mut args = args.iter();
    while let Some(option) = args.next() {
        match option.as_str() {
            "--instrument" if !simulation && instrument.is_none() => {
                instrument = Some(
                    InstrumentKind::parse(args.next().ok_or(USAGE)?)
                        .ok_or("unknown instrument; use basic, piano, spectral, strings, violin, viola, cello, double-bass, analog, flute, clarinet, oboe, bassoon, trumpet, horn, trombone, tuba, timpani, snare-drum, bass-drum, xylophone, glockenspiel, cymbal or sampler")?,
                );
            }
            "--sample-bank" if !simulation && options.sampler_manifest.is_none() => {
                options.sampler_manifest = Some(Path::new(args.next().ok_or(USAGE)?));
            }
            "--chorus-mix" if !simulation && options.sound.chorus_mix.is_none() => {
                let mix = args.next().ok_or(USAGE)?.parse::<f64>()?;
                if !(0.0..=1.0).contains(&mix) {
                    return Err("chorus mix must be between 0 and 1".into());
                }
                options.sound.chorus_mix = Some(mix);
            }
            "--reverb-mix" if !simulation && options.sound.reverb_mix.is_none() => {
                let mix = args.next().ok_or(USAGE)?.parse::<f64>()?;
                if !(0.0..=1.0).contains(&mix) {
                    return Err("reverb mix must be between 0 and 1".into());
                }
                options.sound.reverb_mix = Some(mix);
            }
            "--monitor" if !simulation && !options.monitor => options.monitor = true,
            "--preset" if !simulation && options.preset_path.is_none() => {
                options.preset_path = Some(Path::new(args.next().ok_or(USAGE)?));
            }
            "--effects-graph" if !simulation && options.effect_graph.is_none() => {
                options.effect_graph = Some(Path::new(args.next().ok_or(USAGE)?));
            }
            "--program-bank" if !simulation && options.program_bank.is_none() => {
                options.program_bank = Some(Path::new(args.next().ok_or(USAGE)?));
            }
            "--ump-route" if !simulation => {
                let value = args.next().ok_or(USAGE)?;
                let (group, channel) = value
                    .split_once(':')
                    .ok_or("expected --ump-route GROUP:CHANNEL")?;
                let channel = channel
                    .parse::<u8>()?
                    .checked_sub(1)
                    .ok_or("MIDI channel must be 1–16")?;
                let address = RouteAddress::new(group.parse()?, channel)
                    .ok_or("UMP group must be 0–15 and MIDI channel 1–16")?;
                options.ump_routes.push(address);
            }
            "--ump-group" if !simulation && options.ump_group.is_none() => {
                let group = args.next().ok_or(USAGE)?.parse::<u8>()?;
                if group > 15 {
                    return Err("UMP group must be between 0 and 15".into());
                }
                options.ump_group = Some(group);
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
    options.sound.instrument = instrument.unwrap_or_default();
    if (options.sound.instrument == InstrumentKind::Sampler) != options.sampler_manifest.is_some() {
        return Err("--instrument sampler and --sample-bank must be used together".into());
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
    let (ump, ump_error) = match ump_device::endpoints() {
        Ok(endpoints) => (endpoints, None),
        Err(error) => (Vec::new(), Some(error.to_string())),
    };
    let inventory = serde_json::json!({
        "midi_inputs": midi,
        "pcm_playback": playback,
        "midi_error": midi_error,
        "ump_endpoints": ump,
        "ump_error": ump_error,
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
        [mode, device, output, rate, channels, frames] if mode == "--record-sample" => {
            let clip = raspberry_pi_synth::hardware::capture::record_clip(
                device,
                rate.parse()?,
                channels.parse()?,
                frames.parse()?,
            )
            .map_err(std::io::Error::other)?;
            clip.write_wav(output)?;
            Ok(())
        }
        [mode, input, output, start, end, rest @ ..]
            if (mode == "--cut-sample" && rest.len() <= 1)
                || (mode == "--trim-sample" && rest.is_empty()) =>
        {
            let mut clip = Clip::read_wav(input)?;
            let range = start.parse()?..end.parse()?;
            match (mode.as_str(), rest) {
                ("--trim-sample", _) => clip.trim(range)?,
                (_, [overlap]) => clip.cut_with_crossfade(range, overlap.parse()?)?,
                _ => clip.cut(range)?,
            }
            clip.write_wav(output)?;
            Ok(())
        }
        [mode, destination] if mode == "--save-preset" => {
            preset::save_patch(Path::new(destination), Patch::default()).map(drop)?;
            Ok(())
        }
        [mode, destination, source] if mode == "--save-preset" => {
            let patch = preset::decode_patch(&preset::read(Path::new(source))?)?;
            preset::save_patch(Path::new(destination), patch).map(drop)?;
            Ok(())
        }
        [mode, endpoint, device, options @ ..] if mode == "--ump" => play(
            MidiSource::Ump(PathBuf::from(endpoint)),
            device,
            parse_options(options, false)?,
        ),
        [mode, client, port, device, options @ ..] if mode == "--midi-names" => {
            let source = InputSelector::Named(InputName {
                client: client.clone(),
                port: port.clone(),
            });
            play(
                MidiSource::Sequencer(source),
                device,
                parse_options(options, false)?,
            )
        }
        [source, device, options @ ..] if !source.starts_with('-') => {
            let source =
                InputSelector::address(source).ok_or("expected numeric MIDI client:port")?;
            play(
                MidiSource::Sequencer(source),
                device,
                parse_options(options, false)?,
            )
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
            ..renderer.routes[0].synth.parameters()
        };
        preset::save(&path, changed).unwrap();
        let parameters = changed_preset(&mut previous, preset::read(&path).unwrap())
            .unwrap()
            .unwrap();
        assert!(
            renderer.routes[0]
                .synth
                .set_parameters(parameters.parameters)
        );

        std::fs::write(&path, b"{invalid").unwrap();
        assert!(
            changed_preset(&mut previous, preset::read(&path).unwrap())
                .unwrap()
                .is_err()
        );
        assert!(changed_preset(&mut previous, preset::read(&path).unwrap()).is_none());
        assert_eq!(renderer.routes[0].synth.parameters(), changed);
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
            ..renderer.routes[0].synth.parameters()
        };
        assert!(renderer.routes[0].synth.set_parameters(parameters));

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
                assert_eq!(renderer.routes[0].synth.parameters(), parameters);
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
