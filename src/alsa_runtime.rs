#[path = "groovebox.rs"]
mod groovebox;
use groovebox::Groovebox;
#[cfg(test)]
#[path = "render_profile.rs"]
mod render_profile;
#[path = "vocoder_input.rs"]
mod vocoder_input;
use vocoder_input::{LiveVocoder, Source as VocoderSource};

use std::error::Error;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use alsa::Direction;
use alsa::poll::{self, Descriptors, Flags};
use alsa::seq::{Connect, EvCtrl, EvNote, Event, EventType};
use raspberry_pi_synth::PolySynth;
use raspberry_pi_synth::audio::{LinearGain, MixGate, MixStrip, StereoFrame, StereoFrame64};
use raspberry_pi_synth::effects::{
    self, CompressorSettings, DimensionChorus, EffectRack, SkyReverb, StereoDelay, VocoderSettings,
};
use raspberry_pi_synth::hardware::midi::{
    self as midi_device, Connection, InputName, InputSelector,
};
use raspberry_pi_synth::hardware::panel::{self, Panel};
use raspberry_pi_synth::hardware::pcm::{
    self as pcm_output, Config, Encoding, RATES, Settings, device_unavailable, write_block,
};
use raspberry_pi_synth::hardware::ump as ump_device;
use raspberry_pi_synth::instruments::{InstrumentKind, StereoInstrument};
use raspberry_pi_synth::midi::{ControlValue, MemberEvent, Message, MpeZone, Transport};
use raspberry_pi_synth::preset::{self, OutputParameters, Patch, ProgramAddress};
use raspberry_pi_synth::rhythm::{Hit, Sequence, Sequencer};
use raspberry_pi_synth::sampler::{Bank, BankCache, Clip};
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
const VOCODER_MIX_CC: u8 = 51;
const DEFAULT_VOCODER_MIC_RATE: u32 = 48_000;
const UPPER_MANAGER_ROUTE: u16 = u16::MAX - 3;
const LOWER_MANAGER_ROUTE: u16 = u16::MAX - 2;

fn manager_zone(route: u16) -> Option<MpeZone> {
    match route {
        LOWER_MANAGER_ROUTE => Some(MpeZone::Lower),
        UPPER_MANAGER_ROUTE => Some(MpeZone::Upper),
        _ => None,
    }
}
const MPE_MEMBER_ROUTE: u16 = u16::MAX - 1;
const UNMAPPED_ROUTE: u16 = u16::MAX;
const RECONNECT_DELAY: Duration = Duration::from_secs(1);

struct TimedMessage {
    at: Instant,
    route: u16,
    message: Message,
}

#[derive(Default)]
struct MidiIngress {
    managers: [Option<u16>; 2],
    active_members: [AtomicU8; 2],
    pending_manager_data: AtomicUsize,
    overflow: AtomicBool,
    rejected: AtomicU64,
    input_overruns: AtomicU64,
}

impl MidiIngress {
    fn member_route(&self, channel: u8) -> Option<u16> {
        for zone in [MpeZone::Lower, MpeZone::Upper] {
            let count = self.active_members[zone as usize].load(Ordering::Acquire);
            if (1..=count).contains(&zone.member_number(channel)) {
                return self.managers[zone as usize];
            }
        }
        None
    }

    fn finish_event(&self, route: u16) {
        if manager_zone(route).is_some() {
            self.pending_manager_data.fetch_sub(1, Ordering::Release);
        }
    }

    fn input_overrun(&self) {
        self.input_overruns.fetch_add(1, Ordering::Relaxed);
        self.overflow.store(true, Ordering::Release);
    }
}

struct MidiSender {
    queue: Producer<TimedMessage>,
    ingress: Arc<MidiIngress>,
    clock_groups: u16,
}

impl MidiSender {
    fn send(&mut self, at: Instant, message: Message) {
        if let Message::Transport(transport) = message {
            self.send_transport(at, 0, transport);
        } else {
            self.send_routed(at, 0, message);
        }
    }

    fn dispatch(
        &mut self,
        at: Instant,
        address: RouteAddress,
        message: Message,
        routes: &[u16; ROUTE_COUNT],
    ) {
        if let Message::Transport(transport) = message {
            self.send_transport(at, address.group(), transport);
        } else {
            let index = routes[address.index()];
            if index == MPE_MEMBER_ROUTE {
                // A queued Data Entry may enable this channel before its Note On.
                if self.ingress.pending_manager_data.load(Ordering::Acquire) == 0
                    && self.ingress.member_route(address.channel()).is_none()
                {
                    return;
                }
                if let Some(event) = MemberEvent::from_midi(message) {
                    self.send_routed(
                        at,
                        MPE_MEMBER_ROUTE,
                        Message::MpeMember {
                            channel: address.channel(),
                            event,
                        },
                    );
                }
            } else if index != UNMAPPED_ROUTE && !matches!(message, Message::ChannelPressure(_)) {
                let route = if let Some(zone) = manager_zone(index)
                    && !matches!(message, Message::ControlChange { number: 6, .. })
                {
                    self.ingress.managers[zone as usize].expect("configured MPE manager")
                } else {
                    index
                };
                self.send_routed(at, route, message);
            }
        }
    }

    fn send_transport(&mut self, at: Instant, group: u8, transport: Transport) {
        if self.clock_groups & (1 << group) != 0 {
            self.send_routed(at, u16::from(group), Message::Transport(transport));
        }
    }

    fn send_routed(&mut self, at: Instant, route: u16, message: Message) {
        // Resume accepting events after the consumer drains and resets.
        if self.ingress.overflow.load(Ordering::Acquire) {
            self.ingress.rejected.fetch_add(1, Ordering::Relaxed);
            return;
        }
        if manager_zone(route).is_some() {
            self.ingress
                .pending_manager_data
                .fetch_add(1, Ordering::Relaxed);
        }
        if self
            .queue
            .push(TimedMessage { at, route, message })
            .is_err()
        {
            self.ingress.finish_event(route);
            self.ingress.rejected.fetch_add(1, Ordering::Relaxed);
            self.ingress.overflow.store(true, Ordering::Release);
        }
    }
}

struct Route {
    rendered_frames: u64,
    output_pair: usize,
    separate_mix: Vec<StereoFrame64>,
    address: RouteAddress,
    kind: InstrumentKind,
    synth: PolySynth,
    instrument: Option<StereoInstrument>,
    rhythm: Option<Sequencer>,
    output: OutputStage,
    mix_gate: MixGate,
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
        let rhythm = sound
            .rhythm
            .map(|sequence| {
                Sequencer::new(Arc::clone(sequence), rate)
                    .ok_or("invalid rhythm sequence or sample rate")
            })
            .transpose()?;
        synth.set_parameters(patch.parameters);
        Ok(Self {
            rendered_frames: 0,
            output_pair: 0,
            separate_mix: Vec::new(),
            address,
            kind: sound.instrument,
            synth,
            instrument,
            rhythm,
            output: OutputStage::new(rate, patch.output, sound)?,
            mix_gate: MixGate::new(rate),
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
                self.stop_external_clock();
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
                number: VOCODER_MIX_CC,
                value,
            } if self.output.vocoder.is_some() => {
                self.output
                    .vocoder
                    .as_mut()
                    .unwrap()
                    .set_mix(ControlValue::Midi1(value).unit());
            }
            Message::Midi2ControlChange {
                number: VOCODER_MIX_CC,
                value,
            } if self.output.vocoder.is_some() => {
                self.output
                    .vocoder
                    .as_mut()
                    .unwrap()
                    .set_mix(ControlValue::Midi2(value).unit());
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
        if let Some(clock) = &mut self.rhythm {
            let control = match message {
                Message::ControlChange { number, value } if value <= 127 => {
                    Some((number, ControlValue::Midi1(value)))
                }
                Message::Midi2ControlChange { number, value } => {
                    Some((number, ControlValue::Midi2(value)))
                }
                _ => None,
            };
            if let Some((number, value)) = control {
                match number {
                    76 => clock.set_running(value.is_on()),
                    77 => clock.select_pattern((value.unit() * 127.0).round() as usize),
                    78 => clock.set_bpm(30.0 + 270.0 * value.unit()),
                    79 => clock.set_swing(0.75 * value.unit()),
                    82 if value.is_on() => clock.select_song(),
                    _ => {}
                }
            }
        }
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

    fn stop_external_clock(&mut self) {
        if let Some(clock) = &mut self.rhythm {
            clock.midi_disconnected();
        }
    }

    fn apply_transport(
        &mut self,
        message: Transport,
        frame: usize,
        mono: &mut [f32],
        scratch: &mut [StereoFrame],
        mix: &mut [StereoFrame64],
    ) {
        let now = self.rendered_frames + frame.saturating_sub(self.cursor) as u64;
        let Some(hits) = self
            .rhythm
            .as_mut()
            .and_then(|clock| clock.transport_at(message, now))
        else {
            return;
        };
        if hits.is_empty() {
            return;
        }
        // End the clock borrow before rendering the route to the hit frame.
        let mut triggers = [Hit {
            note: 0,
            velocity: 0,
        }; 8];
        let triggers = &mut triggers[..hits.len()];
        triggers.copy_from_slice(hits);
        self.render_to(frame, mono, scratch, mix);
        if let Some(instrument) = &mut self.instrument {
            for hit in triggers {
                instrument.trigger_sample(hit.note, f64::from(hit.velocity) / 127.0);
            }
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
        mix: &mut [StereoFrame64],
    ) {
        if frame <= self.cursor {
            return;
        }
        #[cfg(test)]
        let _route_profile = render_profile::span(render_profile::Stage::Route);
        let mix = if self.output_pair == 0 {
            mix
        } else {
            self.separate_mix.as_mut_slice()
        };
        let range = self.cursor..frame;
        self.cursor = frame;
        self.rendered_frames += range.len() as u64;
        if let Some(clock) = &mut self.rhythm
            && clock.missing_clock_deadline(self.rendered_frames).is_some()
        {
            clock.midi_disconnected();
        }
        if let Some(instrument) = &mut self.instrument {
            let output = &mut scratch[range.clone()];
            let destination = &mut mix[range];
            let gain_db = self.synth.parameters().gain_db;
            let length = destination.len();
            let mut start = 0;
            let mut render = |instrument: &mut StereoInstrument, start: usize, end: usize| {
                self.output.mix_instrument(
                    instrument,
                    gain_db,
                    &mut self.mix_gate,
                    &mut output[start..end],
                    &mut destination[start..end],
                );
            };
            if let Some(clock) = &mut self.rhythm {
                while let Some((offset, hits)) = clock.next_step(length - start) {
                    if offset > 0 {
                        render(instrument, start, start + offset);
                        start += offset;
                    }
                    for hit in hits {
                        instrument.trigger_sample(hit.note, f64::from(hit.velocity) / 127.0);
                    }
                }
            }
            if start < length {
                render(instrument, start, length);
            }
            return;
        }
        let has_audio = self.synth.has_audio();
        if !has_audio {
            self.synth.advance_silence(range.len());
            if !self.output.delay.has_tail()
                && self.output.vocoder.is_none()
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
                if let Some(compressor) = &mut self.output.compressor {
                    compressor.advance_silence(range.len());
                }
                self.mix_gate.advance_silence(range.len());
                return;
            }
        }
        let input = &mut mono[range.clone()];
        let output = &mut scratch[range.clone()];
        if has_audio {
            #[cfg(test)]
            let _instrument_profile =
                render_profile::span_frames(render_profile::Stage::Instrument, input.len());
            self.synth.render(input);
        } else {
            input.fill(0.0);
        }
        self.output.process(input, output);
        self.mix_gate.mix_into_f64(output, &mut mix[range]);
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
    compressor: Option<CompressorSettings>,
    sampler_bank: Option<&'a Arc<Bank>>,
    rhythm: Option<&'a Arc<Sequence>>,
    instrument: InstrumentKind,
    chorus_mix: Option<f64>,
    reverb_mix: Option<f64>,
}

struct Renderer {
    queue: Consumer<TimedMessage>,
    ingress: Arc<MidiIngress>,
    recovery_discards: u64,
    pcm_restart_discards: u64,
    render_peak: Option<Duration>,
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
    panel: Option<Panel>,
    groovebox: Option<Groovebox>,
    track_start: usize,
}

impl Renderer {
    fn from_routes(sample_rate: u32, routes: Vec<Route>) -> (Self, MidiSender) {
        let track_start = routes.len();
        let clock_groups = routes
            .iter()
            .filter(|route| {
                route
                    .rhythm
                    .as_ref()
                    .is_some_and(Sequencer::uses_midi_clock)
            })
            .fold(0, |groups, route| groups | (1 << route.address.group()));
        let queue_capacity = if routes.len() > 1 || routes[0].synth.mpe_capacity() > 0 {
            MULTI_ROUTE_QUEUE_CAPACITY
        } else {
            QUEUE_CAPACITY
        };
        let (producer, consumer) = RingBuffer::new(queue_capacity);
        let mut ingress = MidiIngress::default();
        for (index, route) in routes.iter().enumerate() {
            if let Some(zone) = route.synth.mpe_zone() {
                ingress.managers[zone as usize] = Some(index as u16);
                ingress.active_members[zone as usize] = AtomicU8::new(route.synth.mpe_members());
            }
        }
        let ingress = Arc::new(ingress);
        (
            Self {
                queue: consumer,
                ingress: Arc::clone(&ingress),
                recovery_discards: 0,
                pcm_restart_discards: 0,
                render_peak: None,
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
                panel: None,
                groovebox: None,
                track_start,
            },
            MidiSender {
                queue: producer,
                ingress,
                clock_groups,
            },
        )
    }

    fn single_basic(rate: u32, patch: Patch) -> Result<(Self, MidiSender), Box<dyn Error>> {
        let route = Route::new(RouteAddress::DEFAULT, rate, patch, SoundOptions::default())?;
        Ok(Self::from_routes(rate, vec![route]))
    }

    #[cfg(test)]
    fn new(sample_rate: u32) -> (Self, MidiSender) {
        Self::single_basic(sample_rate, Patch::default()).unwrap()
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
        if let Some(groovebox) = &mut self.groovebox {
            groovebox.disconnected(&mut self.routes[self.track_start..]);
        }
        for route in &mut self.routes {
            route.stop_external_clock();
            route.synth.reset_voices();
            if let Some(instrument) = &mut route.instrument {
                instrument.reset();
            }
            route.output.reset();
        }
        self.accept_after = Some(now);
        self.render_peak = None;
    }

    #[cfg(test)]
    fn render(&mut self, start: Instant, mono: &mut [f32]) {
        let mut scratch = vec![[0.0; 2]; mono.len()];
        let mut mix = vec![[0.0; 2]; mono.len()];
        self.render_stereo(start, mono, &mut scratch, &mut mix);
    }

    fn service_panel(&mut self) {
        let Some(panel) = &mut self.panel else { return };
        let route = &mut self.routes[0];
        // Budget panel work independently of the timestamped MIDI input.
        for _ in 0..8 {
            let Ok(command) = panel.commands.pop() else {
                break;
            };
            if let panel::Command::Program(direction) = command {
                let Some(bank) = &mut self.programs else {
                    continue;
                };
                let current = route
                    .active_program
                    .map_or(if direction > 0 { 127 } else { 0 }, |p| p.program);
                for step in 1..=128_i16 {
                    let program =
                        (i16::from(current) + i16::from(direction) * step).rem_euclid(128) as u8;
                    let address = ProgramAddress {
                        bank: route.selected_bank,
                        program,
                    };
                    if bank.get(address).is_some() {
                        route.apply(
                            Message::Midi2ProgramChange {
                                bank: Some(address.bank),
                                program,
                            },
                            &mut self.programs,
                        );
                        break;
                    }
                }
                continue;
            }
            let mut parameters = route.synth.parameters();
            match command {
                panel::Command::Turn(panel::Knob::Cutoff, turns) => {
                    parameters.cutoff_hz = (parameters.cutoff_hz
                        * 1.059_463_094_f64.powi(i32::from(turns)))
                    .clamp(20.0, 20_000.0);
                }
                panel::Command::Turn(panel::Knob::Attack, turns) => {
                    parameters.attack_ms =
                        (parameters.attack_ms + f64::from(turns) * 5.0).clamp(0.0, 5_000.0);
                }
                panel::Command::Turn(panel::Knob::Decay, turns) => {
                    parameters.decay_ms =
                        (parameters.decay_ms + f64::from(turns) * 5.0).clamp(0.0, 5_000.0);
                }
                panel::Command::Waveform => {
                    use raspberry_pi_synth::Waveform;
                    parameters.waveform = if parameters.waveform == Waveform::Sine {
                        Waveform::Saw
                    } else {
                        Waveform::Sine
                    };
                }
                panel::Command::Program(_) => unreachable!("program handled above"),
            }
            route.synth.set_parameters(parameters);
        }
    }

    fn publish_panel(&mut self, xruns: u64) {
        if let Some(panel) = &mut self.panel {
            let route = &self.routes[0];
            panel.publish(panel::Snapshot {
                parameters: route.synth.parameters(),
                program: route.active_program,
                xruns,
            });
        }
    }

    fn render_stereo(
        &mut self,
        start: Instant,
        mono: &mut [f32],
        scratch: &mut [StereoFrame],
        mix: &mut [StereoFrame64],
    ) {
        if let Some(programs) = &mut self.programs {
            programs.refresh();
        }
        if self.ingress.overflow.load(Ordering::Acquire) {
            if let Some(event) = self.pending.take() {
                self.ingress.finish_event(event.route);
                self.recovery_discards += 1;
            }
            for _ in 0..self.queue_capacity {
                let Ok(event) = self.queue.pop() else {
                    break;
                };
                self.ingress.finish_event(event.route);
                self.recovery_discards += 1;
            }
            for route in &mut self.routes[..self.track_start] {
                route.apply(Message::InputReset, &mut self.programs);
            }
            if let Some(groovebox) = &mut self.groovebox {
                groovebox.stop_on_input_loss(&mut self.routes[self.track_start..]);
            }
            self.ingress.overflow.store(false, Ordering::Release);
        }

        self.service_panel();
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
            if let Some(vocoder) = &mut route.output.vocoder {
                #[cfg(test)]
                let _vocoder_profile = render_profile::span(render_profile::Stage::Vocoder);
                vocoder.begin_block(mix.len());
            }
            if route.output_pair != 0 {
                route.separate_mix[..mix.len()].fill([0.0; 2]);
            }
        }
        if let Some(groovebox) = &mut self.groovebox {
            groovebox.begin_block(mix.len());
        }
        let frames = mix.len();
        // Input is drained once. Other routes do not split at this route's events.
        #[cfg(test)]
        let midi_profile = render_profile::span(render_profile::Stage::Midi);
        for _ in 0..QUEUE_CAPACITY {
            let Some(mut event) = self.pending.take().or_else(|| self.queue.pop().ok()) else {
                break;
            };
            if self.accept_after.is_some_and(|cutoff| event.at < cutoff) {
                self.ingress.finish_event(event.route);
                self.pcm_restart_discards += 1;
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
            if let Some(zone) = manager_zone(event.route) {
                let index = self.ingress.managers[zone as usize].expect("configured MPE manager");
                if index == 0
                    && let Some(song) = &mut self.groovebox
                {
                    song.advance(&mut self.routes, frame, mono, scratch, mix);
                }
                let route = &mut self.routes[usize::from(index)];
                let old = route.synth.mpe_members();
                route.render_to(frame, mono, scratch, mix);
                route.apply(event.message, &mut self.programs);
                let active = route.synth.mpe_members();
                if old != active
                    && let Some(peer) = self.ingress.managers[zone.other() as usize]
                {
                    self.routes[usize::from(peer)]
                        .synth
                        .set_mpe_peer_members(active);
                }
                if index == 0
                    && old != active
                    && let Some(song) = &mut self.groovebox
                {
                    song.resize_mpe_recording(old, active);
                }
                if index == 0
                    && let Some(song) = &mut self.groovebox
                {
                    song.capture_expression(&self.routes[0].synth, None);
                }
                self.ingress.active_members[zone as usize].store(active, Ordering::Release);
                self.ingress.finish_event(event.route);
                continue;
            }
            if event.route == MPE_MEMBER_ROUTE {
                let Message::MpeMember { channel, .. } = event.message else {
                    continue;
                };
                // Resolve at the event's frame, after preceding zone changes.
                let Some(index) = self.ingress.member_route(channel) else {
                    continue;
                };
                event.route = index;
            }
            if event.route == 0
                && let Some(song) = &mut self.groovebox
                && let Some(down) = match event.message {
                    Message::ControlChange { number: 64, value } => Some(value >= 64),
                    Message::Midi2ControlChange { number: 64, value } => {
                        Some(ControlValue::Midi2(value).is_on())
                    }
                    Message::ControlChange { number: 121, .. }
                    | Message::Midi2ControlChange { number: 121, .. }
                    | Message::InputReset => Some(false),
                    _ => None,
                }
            {
                song.advance(&mut self.routes, frame, mono, scratch, mix);
                song.record_pedal(down);
            }
            if event.route == 0
                && let Some(song) = &mut self.groovebox
                && song.needs_control_boundary(event.message)
            {
                song.advance(&mut self.routes, frame, mono, scratch, mix);
                song.release_recording_input(self.routes[0].synth.mpe_zone(), event.message);
            }
            if event.route == 0
                && let Some(groovebox) = &mut self.groovebox
                && let Some((note, key_event)) = groovebox.recording_input(event.message)
            {
                groovebox.advance(&mut self.routes, frame, mono, scratch, mix);
                groovebox.record_from(&self.routes[0].synth, event.message, note, key_event);
            }
            if event.message == Message::InputReset {
                if let Some(groovebox) = &mut self.groovebox {
                    groovebox.advance(&mut self.routes, frame, mono, scratch, mix);
                    groovebox.reset_input();
                    groovebox.transport(
                        &mut self.routes,
                        Transport::Stop,
                        frame,
                        mono,
                        scratch,
                        mix,
                    );
                }
                for route in &mut self.routes[..self.track_start] {
                    route.render_to(frame, mono, scratch, mix);
                    route.apply(event.message, &mut self.programs);
                }
            } else if let Message::Transport(message) = event.message {
                if let Some(groovebox) = &mut self.groovebox {
                    if u16::from(groovebox.group()) == event.route {
                        groovebox.transport(&mut self.routes, message, frame, mono, scratch, mix);
                    }
                }
                for route in self
                    .routes
                    .iter_mut()
                    .filter(|route| u16::from(route.address.group()) == event.route)
                {
                    route.apply_transport(message, frame, mono, scratch, mix);
                }
            } else if event.route == 0
                && let Some(groovebox) = &mut self.groovebox
                && let Some((number, value)) = Groovebox::control(event.message)
            {
                groovebox.advance(&mut self.routes, frame, mono, scratch, mix);
                let tracks = &mut self.routes[self.track_start..];
                if number == 76 && !value.is_on() {
                    for route in tracks.iter_mut() {
                        route.render_to(frame, mono, scratch, mix);
                    }
                }
                groovebox.apply_control(tracks, number, value, |route| {
                    route.render_to(frame, mono, scratch, mix);
                });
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
                if event.route == 0
                    && let Some(song) = &mut self.groovebox
                    && song.needs_control_boundary(event.message)
                {
                    let channel = match event.message {
                        // Member RPN 0 sets the bend range for the entire zone.
                        Message::MpeMember {
                            event: MemberEvent::RegisteredControl { .. },
                            ..
                        } => None,
                        Message::MpeMember { channel, .. } => Some(channel),
                        _ => None,
                    };
                    song.capture_expression(&route.synth, channel);
                }
            }
        }
        #[cfg(test)]
        drop(midi_profile);
        if let Some(groovebox) = &mut self.groovebox {
            groovebox.advance(&mut self.routes, frames, mono, scratch, mix);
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
        effects::limit_peaks_f64(mix);
        if let Some(groovebox) = &mut self.groovebox {
            groovebox.service_save();
        }
    }
}

fn receive_midi(
    connection: Connection,
    routes: &[u16; ROUTE_COUNT],
    sender: &mut MidiSender,
) -> alsa::Result<()> {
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
                if let Some((address, message)) = midi_device::decode_routed(&event) {
                    sender.dispatch(Instant::now(), address, message, routes);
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
                sender.ingress.input_overrun();
            }
            Err(error) => return Err(error),
        }
    }
}

fn read_midi(
    mut selection: InputSelector,
    routes: [u16; ROUTE_COUNT],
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
                if let Err(error) = receive_midi(connection, &routes, &mut sender) {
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
                    sender.dispatch(at, address, message, &routes);
                });
                connected.store(false, Ordering::Relaxed);
                if result.as_ref().is_err_and(|error| {
                    matches!(error.raw_os_error(), Some(libc::EPIPE | libc::ENOSPC))
                }) {
                    // Recovery already resets all routes.
                    sender.ingress.input_overrun();
                } else {
                    sender.send(Instant::now(), Message::InputReset);
                }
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
    renderer: &mut Renderer,
    midi_connected: &AtomicBool,
    pcm_config: Option<Config>,
    xruns: u64,
) {
    if let Some(publisher) = publisher {
        publisher.publish(Instant::now(), |routes| {
            let primary = &renderer.routes[0];
            let mut active_voices = 0;
            for (index, route) in renderer.routes.iter().enumerate() {
                let voices = if pcm_config.is_some() {
                    route.active_voice_count()
                } else {
                    0
                };
                active_voices += voices;
                routes.push(RouteStatus {
                    output_pair: route.output_pair + 1,
                    stream_missing_voice_frames: route
                        .instrument
                        .as_ref()
                        .and_then(StereoInstrument::stream_missing_voice_frames),
                    vocoder: route.output.vocoder.as_ref().map(LiveVocoder::status),
                    instrument: route.kind,
                    mpe_lower_members: if index < renderer.track_start {
                        route.synth.mpe_lower_members()
                    } else {
                        0
                    },
                    mpe: route
                        .synth
                        .mpe_zone()
                        .filter(|_| index < renderer.track_start)
                        .map(|zone| {
                            let (manager_bend_semitones, member_bend_semitones) =
                                route.synth.mpe_bend_ranges();
                            monitor::MpeStatus {
                                zone,
                                active_members: route.synth.mpe_members(),
                                available_members: route.synth.mpe_limit(),
                                capacity: route.synth.mpe_capacity(),
                                manager_bend_semitones,
                                member_bend_semitones,
                                rejected_zone_changes: route.synth.mpe_rejected_zones(),
                            }
                        }),
                    group: route.address.group(),
                    channel: route.address.channel() + 1,
                    active_voices: voices,
                    bank_number: route.active_program.map(|address| address.bank),
                    program_number: route.active_program.map(|address| address.program),
                    effects: route.output.rack.as_ref().map(EffectRack::status),
                    recording_capacity_rejections: index
                        .checked_sub(renderer.track_start)
                        .and_then(|index| {
                            renderer
                                .groovebox
                                .as_ref()?
                                .recording_capacity_rejections(index)
                        }),
                    track_mix: index.checked_sub(renderer.track_start).and_then(|index| {
                        renderer
                            .groovebox
                            .as_ref()?
                            .track_mix(index, route.mix_gate.is_muted())
                    }),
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
                midi_rejected: renderer.ingress.rejected.load(Ordering::Relaxed),
                midi_recovery_discards: renderer.recovery_discards,
                midi_pcm_restart_discards: renderer.pcm_restart_discards,
                midi_input_overruns: renderer.ingress.input_overruns.load(Ordering::Relaxed),
                render_max_us: renderer
                    .render_peak
                    .take()
                    .map(|peak| peak.as_secs_f64() * 1e6),
                sample_rate_hz: pcm_config.map(|config| config.rate),
                period_frames: pcm_config.map(|config| config.period),
                mix_scenes: renderer.groovebox.as_ref().map(Groovebox::scene_status),
                groovebox_playback: renderer.groovebox.as_ref().map(Groovebox::playback_status),
                groovebox_save: renderer.groovebox.as_ref().map(Groovebox::save_status),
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
    vocoder: Option<LiveVocoder>,
    compressor: Option<effects::StereoCompressor>,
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
            vocoder: None,
            compressor: sound
                .compressor
                .map(|settings| {
                    effects::StereoCompressor::with_settings(rate, settings)
                        .ok_or("invalid compressor settings")
                })
                .transpose()?,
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

    fn mix_instrument(
        &mut self,
        instrument: &mut StereoInstrument,
        gain_db: f64,
        gate: &mut MixGate,
        scratch: &mut [StereoFrame],
        mix: &mut [StereoFrame64],
    ) {
        if self.delay.is_bypassed()
            && self.vocoder.is_none()
            && self.compressor.is_none()
            && self.chorus.is_none()
            && self.reverb.is_none()
            && self.rack.is_none()
            && self.tail.is_none()
            && self.graph_transition.is_none()
            && let Some(sampler) = instrument.sampler_mut()
        {
            let mut block = [[0.0; 2]; 128];
            for dest in mix.chunks_mut(block.len()) {
                let samples = &mut block[..dest.len()];
                sampler.render_f64(samples);
                self.instrument_gain.apply_f64(gain_db, samples);
                self.strip.apply_stereo_f64(samples);
                gate.mix_into_f64(samples, dest);
            }
            self.delay.advance_silence(mix.len());
            return;
        }
        instrument.render(scratch);
        self.process_stereo(scratch, gain_db);
        gate.mix_into_f64(scratch, mix);
    }

    fn process_stereo(&mut self, stereo: &mut [StereoFrame], gain_db: f64) {
        self.instrument_gain.apply(gain_db, stereo);
        self.strip.apply_stereo(stereo);
        self.process_effects(stereo);
    }

    fn process_effects(&mut self, stereo: &mut [StereoFrame]) {
        if let Some(vocoder) = &mut self.vocoder {
            #[cfg(test)]
            let _vocoder_profile =
                render_profile::span_frames(render_profile::Stage::Vocoder, stereo.len());
            vocoder.process(stereo);
        }
        if let Some(compressor) = &mut self.compressor {
            compressor.process(stereo);
        }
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
        if let Some(vocoder) = &mut self.vocoder {
            vocoder.reset();
        }
        if let Some(compressor) = &mut self.compressor {
            compressor.reset();
        }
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
    Osc(std::net::UdpSocket),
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
        mut live_routes,
        output_pairs,
        mpe_lower,
        mpe_upper,
        program_bank,
        effect_graph,
        output,
        sound,
        sampler_manifest,
        rhythm_path,
        groovebox_path,
        panel_gpio,
        panel_oled,
        vocoder_source,
        vocoder_route,
        vocoder_settings,
        vocoder_mic_rate,
    } = options;
    if matches!(&source, MidiSource::Sequencer(_)) {
        if ump_group.is_some() || live_routes.iter().any(|route| route.assignment.is_none()) {
            return Err("--ump-group and --ump-route require --ump".into());
        }
        if live_routes.iter().any(|route| route.address.group() != 0) {
            return Err("ALSA Sequencer live routes use group 0".into());
        }
    }
    if live_routes.is_empty() {
        let group = ump_group.unwrap_or(0);
        let default_channel = if mpe_upper.is_some() && mpe_lower.is_none() {
            15
        } else {
            0
        };
        live_routes.push(LiveRoute {
            address: RouteAddress::new(group, midi_channel.unwrap_or(default_channel)).unwrap(),
            assignment: None,
        });
        if mpe_lower.is_some() && mpe_upper.is_some() {
            live_routes.push(LiveRoute {
                address: RouteAddress::new(group, 15).unwrap(),
                assignment: None,
            });
        }
    } else if ump_group.is_some() || midi_channel.is_some() {
        return Err("explicit routes cannot be combined with --ump-group or --midi-channel".into());
    }
    let default_assignment = RouteInstrument {
        kind: sound.instrument,
        bank: sampler_manifest,
    };
    let mut route_map = [UNMAPPED_ROUTE; ROUTE_COUNT];
    for (index, route) in live_routes.iter().enumerate() {
        let slot = &mut route_map[route.address.index()];
        if *slot != UNMAPPED_ROUTE {
            return Err(format!(
                "duplicate live route {}:{}",
                route.address.group(),
                route.address.channel() + 1
            )
            .into());
        }
        *slot = index as u16;
    }
    let primary = &live_routes[0];
    if mpe_lower.is_some()
        && (primary.address.channel() != 0
            || !matches!(
                primary.assignment.unwrap_or(default_assignment).kind,
                InstrumentKind::Basic | InstrumentKind::Analog
            ))
    {
        return Err(
            "--mpe-lower requires basic or analog on channel 1 of the first live route".into(),
        );
    }
    if panel_gpio.is_some()
        && !matches!(
            primary.assignment.unwrap_or(default_assignment).kind,
            InstrumentKind::Basic | InstrumentKind::Analog
        )
    {
        return Err("GPIO panel controls require basic or analog on the first live route".into());
    }
    if rhythm_path.is_some()
        && !live_routes.iter().any(|route| {
            route.assignment.unwrap_or(default_assignment).kind == InstrumentKind::Sampler
        })
    {
        return Err("--rhythm requires a sampler route with a sample bank".into());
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
    let mut banks = BankCache::default();
    let rhythm = rhythm_path.map(Sequence::load).transpose()?.map(Arc::new);
    if rhythm
        .as_ref()
        .is_some_and(|sequence| sequence.uses_mix_scenes())
    {
        return Err("song section mix_scene requires a --groovebox song with mix_scenes".into());
    }
    let mut routes = Vec::with_capacity(live_routes.len());
    for route in &live_routes {
        let assignment = route.assignment.unwrap_or(default_assignment);
        let bank = assignment.bank.map(|path| banks.load(path)).transpose()?;
        let options = SoundOptions {
            instrument: assignment.kind,
            sampler_bank: bank.as_ref(),
            rhythm: rhythm
                .as_ref()
                .filter(|_| assignment.kind == InstrumentKind::Sampler),
            ..sound
        };
        routes.push(Route::new(route.address, settings.rate, patch, options)?);
    }
    if let Some(source) = vocoder_source {
        let address = vocoder_route.unwrap_or(primary.address);
        let route = routes
            .iter_mut()
            .find(|route| route.address == address)
            .ok_or("vocoder route must be a configured live MIDI route")?;
        let settings_file: VocoderSettings = vocoder_settings
            .map(preset::read)
            .transpose()?
            .map(|bytes| serde_json::from_slice(&bytes))
            .transpose()?
            .unwrap_or_default();
        route.output.vocoder = Some(LiveVocoder::start(
            source,
            vocoder_mic_rate.unwrap_or(DEFAULT_VOCODER_MIC_RATE),
            settings.rate,
            settings_file,
        )?);
    }
    let song = groovebox_path
        .map(|path| {
            Groovebox::load(
                path,
                settings.rate,
                primary.address.group(),
                patch,
                &mut banks,
            )
        })
        .transpose()?;
    let mut used = route_map;
    if let Some((_, tracks)) = &song {
        for track in tracks {
            let id = track.address.index();
            if used[id] != UNMAPPED_ROUTE {
                return Err(
                    "groovebox track channels must be unique and distinct from live routes".into(),
                );
            }
            used[id] = 0;
        }
    }
    if let (Some(lower), Some(upper)) = (mpe_lower, mpe_upper)
        && lower + upper > 14
    {
        return Err("MPE zones overlap: two managers leave 14 member channels".into());
    }
    for (zone, count, peer_count) in [
        (MpeZone::Lower, mpe_lower, mpe_upper),
        (MpeZone::Upper, mpe_upper, mpe_lower),
    ] {
        let Some(count) = count else {
            continue;
        };
        let group = primary.address.group();
        let manager = RouteAddress::new(group, zone.manager_channel()).unwrap();
        let Some(route) = routes.iter_mut().find(|r| {
            r.address == manager && matches!(r.kind, InstrumentKind::Basic | InstrumentKind::Analog)
        }) else {
            return Err(format!(
                "MPE {zone:?} requires a basic or analog live route on group {group}, channel {}",
                manager.channel() + 1
            )
            .into());
        };
        let mut capacity = 0;
        for number in 1..=15 {
            let address = RouteAddress::new(group, zone.member_channel(number)).unwrap();
            if used[address.index()] != UNMAPPED_ROUTE {
                break;
            }
            capacity = number;
            route_map[address.index()] = MPE_MEMBER_ROUTE;
        }
        if capacity == 0 || !route.synth.prepare_mpe_zone(zone, count, capacity) {
            return Err(format!("MPE {zone:?} has {capacity} contiguous member channels available before an assigned route").into());
        }
        if let Some(peer) = peer_count {
            route.synth.set_mpe_peer_members(peer);
        }
        route_map[manager.index()] = match zone {
            MpeZone::Lower => LOWER_MANAGER_ROUTE,
            MpeZone::Upper => UPPER_MANAGER_ROUTE,
        };
    }
    let (mut renderer, mut sender) = Renderer::from_routes(settings.rate, routes);
    if let Some((groovebox, tracks)) = song {
        sender.clock_groups |= groovebox.clock_mask();
        renderer.routes.extend(tracks);
        renderer.groovebox = Some(groovebox);
    }
    let graph_addresses: Vec<_> = renderer.routes.iter().map(|route| route.address).collect();
    let mut pairs = 1;
    for (address, pair) in output_pairs {
        let route = renderer
            .routes
            .iter_mut()
            .find(|route| route.address == address)
            .ok_or("output pair refers to an unconfigured route")?;
        route.output_pair = pair - 1;
        pairs = pairs.max(pair);
    }
    let catalog_channel = (enable_monitor && effect_graph.is_some()).then(ProgramCatalog::channel);
    let catalog = catalog_channel.as_ref().map(|(catalog, _)| catalog.clone());
    let prepared_graph = effect_graph
        .map(|path| GraphLoader::start(path, settings.rate, &graph_addresses, catalog_channel))
        .transpose()?;

    if let Some((loader, mut initial)) = prepared_graph {
        renderer.install_graphs(&mut initial);
        renderer.graph_loader = Some(loader);
    }
    eprintln!(
        "Startup sample storage: {} bytes of decoded PCM",
        banks.pcm_bytes()
    );
    drop(banks);
    for route in &renderer.routes {
        let output = &route.output;
        let bytes = output.delay.buffer_bytes()
            + output
                .chorus
                .as_ref()
                .map_or(0, DimensionChorus::buffer_bytes)
            + output.reverb.as_ref().map_or(0, SkyReverb::buffer_bytes)
            + output.rack.as_ref().map_or(0, EffectRack::buffer_bytes);
        eprintln!(
            "Route {}:{} effect buffers: {bytes} bytes",
            route.address.group(),
            route.address.channel() + 1
        );
    }
    renderer.programs = program_bank.map(LiveProgramBanks::start).transpose()?;
    let preset_name = preset_path
        .and_then(Path::file_stem)
        .map(|name| name.to_string_lossy().into_owned());
    renderer.panel = panel_gpio
        .map(|chip| Panel::start(chip, panel_oled, preset_name.clone()))
        .transpose()?;
    let mut publisher = if enable_monitor {
        let (publisher, effects) = monitor::start(preset_name, catalog)?;
        renderer.monitor_effects = Some(effects);
        Some(publisher)
    } else {
        None
    };
    let midi_connected = Arc::new(AtomicBool::new(false));
    let input_status = Arc::clone(&midi_connected);
    std::thread::spawn(move || match source {
        MidiSource::Osc(socket) => {
            let mut buffer = [0u8; 128];
            input_status.store(true, Ordering::Release);
            loop {
                match socket.recv(&mut buffer) {
                    Ok(n) => {
                        if let Some((address, message)) =
                            raspberry_pi_synth::hardware::osc::decode(&buffer[..n])
                        {
                            sender.dispatch(Instant::now(), address, message, &route_map);
                        }
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(error) => {
                        eprintln!("OSC input stopped: {error}");
                        input_status.store(false, Ordering::Release);
                        sender.send(Instant::now(), Message::InputReset);
                        break;
                    }
                }
            }
        }
        MidiSource::Sequencer(source) => read_midi(source, route_map, sender, input_status),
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
        let (pcm, config) = match pcm_output::open_pairs(device, settings, pairs) {
            Ok(opened) => opened,
            Err(error) if device_unavailable(&error) => {
                if !unavailable_reported {
                    eprintln!("Waiting for PCM {device}: {error}");
                    unavailable_reported = true;
                }
                renderer.service_panel();
                renderer.publish_panel(xruns);
                publish_monitor(&mut publisher, &mut renderer, &midi_connected, None, xruns);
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
            "PCM {device}: {rate} Hz {} / {} channels, {period} frames/period, {buffer} frames/buffer",
            encoding.name(),
            pairs * 2
        );
        let lookback = Duration::from_secs_f64(period as f64 / f64::from(rate));
        let mut mono = vec![0.0; period];
        let mut stereo = vec![[0.0; 2]; period];
        let mut scratch = vec![[0.0; 2]; period];
        for route in &mut renderer.routes {
            if route.output_pair != 0 {
                route.separate_mix.resize(period, [0.0; 2]);
            }
        }
        let mut buses = if pairs > 1 {
            vec![[0.0; 2]; period * pairs]
        } else {
            Vec::new()
        };
        let mut bytes = vec![0; period * pairs * encoding.frame_bytes()];
        if reopening {
            renderer.restart_pcm(Instant::now());
        }
        let mut result = pcm_output::write_pairs(&pcm, &io, &bytes, encoding, pairs, &mut xruns);
        while result.is_ok() {
            if let Some(presets) = &mut presets {
                presets.service(&mut renderer);
            }
            let render_start = Instant::now();
            renderer.render_stereo(
                render_start - lookback,
                &mut mono,
                &mut scratch,
                &mut stereo,
            );
            if pairs == 1 {
                encoding.stereo_frames_f64(&stereo, &mut bytes);
            } else {
                buses.fill([0.0; 2]);
                for route in renderer.routes.iter().filter(|r| r.output_pair != 0) {
                    for (frame, sample) in buses.chunks_exact_mut(pairs).zip(&route.separate_mix) {
                        frame[route.output_pair][0] += sample[0];
                        frame[route.output_pair][1] += sample[1];
                    }
                }
                effects::limit_peaks_f64(&mut buses);
                for (frame, sample) in buses.chunks_exact_mut(pairs).zip(&stereo) {
                    frame[0] = *sample;
                }
                encoding.stereo_frames_f64(&buses, &mut bytes);
            }
            if publisher.is_some() {
                let elapsed = render_start.elapsed();
                renderer.render_peak = Some(renderer.render_peak.unwrap_or_default().max(elapsed));
            }
            let previous_xruns = xruns;
            result = pcm_output::write_pairs(&pcm, &io, &bytes, encoding, pairs, &mut xruns);
            if xruns != previous_xruns {
                eprintln!("PCM xruns since launch: {xruns}");
            }
            if result.is_ok() {
                renderer.publish_panel(xruns);
                publish_monitor(
                    &mut publisher,
                    &mut renderer,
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
            publish_monitor(&mut publisher, &mut renderer, &midi_connected, None, xruns);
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
        let (mut renderer, mut sender) = Renderer::single_basic(rate, patch)?;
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
            encoding.stereo_frames_f64(&stereo_frames, &mut pcm_bytes);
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

    let (mut renderer, mut sender) = Renderer::single_basic(rate, patch)?;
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
    encoding.stereo_frames_f64(&stereo_frames, &mut pcm_bytes);
    write_block(&pcm, &io, &pcm_bytes, encoding, &mut xruns)?;
    simulated_note(&mut sender, start, EventType::Noteon, 127);
    renderer.render_stereo(start, &mut mono, &mut scratch, &mut stereo_frames);
    if !mono.iter().any(|&sample| sample != 0.0) {
        return Err("MIDI input did not resume after queue overflow".into());
    }
    encoding.stereo_frames_f64(&stereo_frames, &mut pcm_bytes);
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
    encoding.stereo_frames_f64(&stereo_frames, &mut pcm_bytes);
    write_block(&pcm, &io, &pcm_bytes, encoding, &mut xruns)?;
    pcm.drain()?;
    println!(
        "ALSA null: {rate} Hz {} stereo, {period} frames/period; MIDI onset, release, queue overflow, and gain CC verified.",
        encoding.name()
    );
    Ok(())
}

const USAGE: &str = "usage: synth <MIDI client:port> <PCM device> or synth --midi-names CLIENT PORT <PCM device> or synth --ump ENDPOINT <PCM device> [--ump-group 0–15 | --ump-route GROUP:CHANNEL ...] [--live-route GROUP:CHANNEL INSTRUMENT [SAMPLER_BANK] ...] [--mpe-lower MEMBERS] [--mpe-upper MEMBERS] [--instrument NAME] [--sample-bank JSON] [--rhythm JSON | --groovebox JSON] [--output-pair GROUP:CHANNEL PAIR] [--compressor-db DB | --compressor-settings JSON] [--vocoder-wav WAV | --vocoder-mic PCM] [--vocoder-route GROUP:CHANNEL] [--vocoder-mic-rate HZ] [--vocoder-settings JSON] [--chorus-mix VALUE] [--reverb-mix VALUE] [--preset PATH] [--program-bank DIRECTORY] [--effects-graph PATH] [--monitor] [--panel-gpio CHIP] [--panel-oled I2C] [--sample-rate HZ] [--pcm-format s16|s24|s32] [--period-frames N] [--midi-channel N] [--pan VALUE] [--mix-gain-db DB] [--delay-ms MS] [--delay-feedback VALUE] [--delay-mix VALUE] | synth --list-devices [--no-midi-ci] | synth --probe-pcm hw:DEVICE [--pairs N] | synth --osc-listen IP:PORT PCM [playback options] | synth --midi-cv CLIENT:PORT CHANNEL CALIBRATION.json | synth --simulate [PCM and effects options] | synth --save-preset PATH [SOURCE] | synth --record-sample DEVICE OUTPUT.wav RATE CHANNELS FRAMES [--pcm-format s16|s32] | synth --export-song SONG.json NEW.wav [--sample-rate HZ] [--repeats N] [--effects-graph GRAPH.json] | synth --cut-sample INPUT.wav OUTPUT.wav START END [CROSSFADE_FRAMES] | synth --trim-sample INPUT.wav OUTPUT.wav START END";

#[derive(Clone, Copy)]
struct RouteInstrument<'a> {
    kind: InstrumentKind,
    bank: Option<&'a Path>,
}

struct LiveRoute<'a> {
    address: RouteAddress,
    // --ump-route inherits the global instrument and bank.
    assignment: Option<RouteInstrument<'a>>,
}

#[derive(Default)]
struct Options<'a> {
    settings: Settings,
    preset_path: Option<&'a Path>,
    program_bank: Option<&'a Path>,
    effect_graph: Option<&'a Path>,
    monitor: bool,
    midi_channel: Option<u8>,
    ump_group: Option<u8>,
    live_routes: Vec<LiveRoute<'a>>,
    output_pairs: Vec<(RouteAddress, usize)>,
    mpe_lower: Option<u8>,
    mpe_upper: Option<u8>,
    output: OutputOverrides,
    sound: SoundOptions<'a>,
    sampler_manifest: Option<&'a Path>,
    rhythm_path: Option<&'a Path>,
    groovebox_path: Option<&'a Path>,
    panel_gpio: Option<&'a Path>,
    panel_oled: Option<&'a Path>,
    vocoder_source: Option<VocoderSource<'a>>,
    vocoder_route: Option<RouteAddress>,
    vocoder_settings: Option<&'a Path>,
    vocoder_mic_rate: Option<u32>,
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
            "--vocoder-wav" | "--vocoder-mic"
                if !simulation && options.vocoder_source.is_none() =>
            {
                let value = args.next().ok_or(USAGE)?;
                options.vocoder_source = Some(if option == "--vocoder-wav" {
                    VocoderSource::Wav(Path::new(value))
                } else {
                    VocoderSource::Microphone(value)
                });
            }
            "--vocoder-settings" if !simulation && options.vocoder_settings.is_none() => {
                options.vocoder_settings = Some(Path::new(args.next().ok_or(USAGE)?));
            }
            "--vocoder-mic-rate" if !simulation && options.vocoder_mic_rate.is_none() => {
                let rate = args.next().ok_or(USAGE)?.parse()?;
                if !(8_000..=384_000).contains(&rate) {
                    return Err("vocoder mic rate must be 8000–384000 Hz".into());
                }
                options.vocoder_mic_rate = Some(rate);
            }
            "--compressor-db" if !simulation && options.sound.compressor.is_none() => {
                let threshold_db = args.next().ok_or(USAGE)?.parse()?;
                let settings = CompressorSettings {
                    threshold_db,
                    ..CompressorSettings::default()
                };
                if !settings.is_valid() {
                    return Err("compressor threshold must be -60 to 0 dB".into());
                }
                options.sound.compressor = Some(settings);
            }
            "--compressor-settings" if !simulation && options.sound.compressor.is_none() => {
                let path = Path::new(args.next().ok_or(USAGE)?);
                let settings: CompressorSettings = serde_json::from_slice(&preset::read(path)?)?;
                if !settings.is_valid() {
                    return Err(format!("{}: invalid compressor settings", path.display()).into());
                }
                options.sound.compressor = Some(settings);
            }
            "--instrument" if !simulation && instrument.is_none() => {
                instrument = Some(
                    InstrumentKind::parse(args.next().ok_or(USAGE)?)
                        .ok_or("unknown instrument; use basic, piano, piano-cfx, piano-d274, piano-d282, spectral, strings, violin, viola, cello, double-bass, analog, flute, clarinet, oboe, bassoon, trumpet, horn, trombone, tuba, timpani, snare-drum, bass-drum, xylophone, glockenspiel, cymbal or sampler")?,
                );
            }
            "--panel-gpio" if !simulation && options.panel_gpio.is_none() => {
                options.panel_gpio = Some(Path::new(args.next().ok_or(USAGE)?));
            }
            "--panel-oled" if !simulation && options.panel_oled.is_none() => {
                options.panel_oled = Some(Path::new(args.next().ok_or(USAGE)?));
            }
            "--groovebox" if !simulation && options.groovebox_path.is_none() => {
                options.groovebox_path = Some(Path::new(args.next().ok_or(USAGE)?));
            }
            "--rhythm" if !simulation && options.rhythm_path.is_none() => {
                options.rhythm_path = Some(Path::new(args.next().ok_or(USAGE)?));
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
            "--ump-route" | "--live-route" | "--output-pair" | "--vocoder-route" if !simulation => {
                let value = args.next().ok_or(USAGE)?;
                let (group, channel) = value
                    .split_once(':')
                    .ok_or("expected a route address GROUP:CHANNEL")?;
                let channel = channel
                    .parse::<u8>()?
                    .checked_sub(1)
                    .ok_or("MIDI channel must be 1–16")?;
                let address = RouteAddress::new(group.parse()?, channel)
                    .ok_or("UMP group must be 0–15 and MIDI channel 1–16")?;
                if option == "--vocoder-route" {
                    if options.vocoder_route.replace(address).is_some() {
                        return Err("select one live vocoder route".into());
                    }
                    continue;
                }
                if option == "--output-pair" {
                    let pair = args.next().ok_or(USAGE)?.parse()?;
                    if !(1..=16).contains(&pair)
                        || options.output_pairs.iter().any(|(a, _)| *a == address)
                    {
                        return Err("assign each route once to an output pair in 1–16".into());
                    }
                    options.output_pairs.push((address, pair));
                    continue;
                }
                let assignment = if option == "--live-route" {
                    let name = args
                        .next()
                        .ok_or("--live-route requires an instrument name")?;
                    let kind = InstrumentKind::parse(name)
                        .ok_or_else(|| format!("unknown live route instrument: {name}"))?;
                    let bank = if kind == InstrumentKind::Sampler {
                        let file = args.next().filter(|path| !path.starts_with("--")).ok_or(
                            "--live-route GROUP:CHANNEL sampler requires a bank JSON path",
                        )?;
                        Some(Path::new(file))
                    } else {
                        None
                    };
                    Some(RouteInstrument { kind, bank })
                } else {
                    None
                };
                options.live_routes.push(LiveRoute {
                    address,
                    assignment,
                });
            }
            "--mpe-lower" | "--mpe-upper" if !simulation => {
                let slot = if option == "--mpe-lower" {
                    &mut options.mpe_lower
                } else {
                    &mut options.mpe_upper
                };
                if slot.is_some() {
                    return Err(format!("duplicate {option}").into());
                }
                let count = args.next().ok_or(USAGE)?.parse::<u8>()?;
                if count > 15 {
                    return Err(format!("{option} expects 0–15 member channels").into());
                }
                *slot = Some(count);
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
    if options.vocoder_source.is_none()
        && (options.vocoder_settings.is_some() || options.vocoder_route.is_some())
    {
        return Err("vocoder settings and route require --vocoder-wav or --vocoder-mic".into());
    }
    if options.vocoder_mic_rate.is_some()
        && !matches!(options.vocoder_source, Some(VocoderSource::Microphone(_)))
    {
        return Err("--vocoder-mic-rate requires --vocoder-mic".into());
    }
    if options.groovebox_path.is_some() && options.rhythm_path.is_some() {
        return Err("--groovebox and --rhythm are mutually exclusive".into());
    }
    if options.panel_oled.is_some() && options.panel_gpio.is_none() {
        return Err("--panel-oled requires --panel-gpio".into());
    }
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

fn list_devices(probe_midi_ci: bool) -> Result<(), Box<dyn Error>> {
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
    let (midi_ci, midi_ci_error) = match probe_midi_ci.then(midi_device::discover_ci) {
        Some(Ok(result)) => (Some(result), None),
        Some(Err(error)) => (None, Some(error.to_string())),
        None => (None, None),
    };
    let inventory = serde_json::json!({
        "midi_ci": midi_ci,
        "midi_ci_error": midi_ci_error,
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

fn export_song(song: &Path, wav: &Path, options: &[String]) -> Result<(), Box<dyn Error>> {
    let mut rate = 48_000u32;
    let mut repeats = 1u32;
    let mut graph = None;
    let mut args = options.iter();
    while let Some(flag) = args.next() {
        let value = args.next().ok_or("missing export option value")?;
        match flag.as_str() {
            "--sample-rate" => rate = value.parse()?,
            "--repeats" => repeats = value.parse()?,
            "--effects-graph" => graph = Some(Path::new(value)),
            _ => return Err(format!("unknown export option {flag}").into()),
        }
    }
    if !RATES.contains(&rate) {
        return Err("unsupported WAV sample rate".into());
    }
    if wav.exists() {
        return Err("WAV destination already exists".into());
    }
    let (mut song, mut routes, mut remaining) = Groovebox::prepare(
        song,
        rate,
        0,
        Patch::default(),
        &mut BankCache::default(),
        Some(repeats),
    )?;
    for route in &mut routes {
        if let Some(sampler) = route
            .instrument
            .as_mut()
            .and_then(StereoInstrument::sampler_mut)
        {
            sampler.set_offline_streaming();
        }
    }
    if let Some(path) = graph {
        let graph = effects::EffectGraph::load(path)?;
        for route in &mut routes {
            route.output.rack = Some(graph.prepare_route(rate, route.address)?);
        }
    }
    let directory = wav
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temp = tempfile::NamedTempFile::new_in(directory)?;
    let mut writer = hound::WavWriter::new(
        std::io::BufWriter::new(temp.as_file_mut()),
        hound::WavSpec {
            channels: 2,
            sample_rate: rate,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Int,
        },
    )?;
    let mut mono = [0.0; 512];
    let mut stereo = [[0.0; 2]; 512];
    let mut mix = [[0.0; 2]; 512];
    while remaining != 0 {
        let len = remaining.min(mix.len() as u64) as usize;
        let block = &mut mix[..len];
        block.fill([0.0; 2]);
        for route in &mut routes {
            route.cursor = 0;
        }
        song.begin_block(len);
        song.advance(&mut routes, len, &mut mono, &mut stereo, block);
        for route in &mut routes {
            route.render_to(len, &mut mono, &mut stereo, block);
        }
        effects::limit_peaks_f64(block);
        for &sample in block.iter().flatten() {
            writer.write_sample((sample * 2_147_483_648.0).round() as i32)?;
        }
        remaining -= len as u64;
    }
    for route in &mut routes {
        if route
            .instrument
            .as_mut()
            .and_then(StereoInstrument::sampler_mut)
            .is_some_and(|sampler| sampler.stream_read_failed())
        {
            return Err("could not read a streamed sample while exporting".into());
        }
    }
    writer.finalize()?;
    temp.as_file().sync_all()?;
    temp.persist_noclobber(wav)?;
    Ok(())
}

pub fn run() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [mode, source, channel, config] if mode == "--midi-cv" => {
            raspberry_pi_synth::hardware::cv::run(
                InputSelector::address(source).ok_or("expected MIDI client:port")?,
                channel.parse()?,
                Path::new(config),
            )
        }
        [mode, bind, device, options @ ..] if mode == "--osc-listen" => {
            let socket = std::net::UdpSocket::bind(bind.parse::<std::net::SocketAddr>()?)?;
            play(
                MidiSource::Osc(socket),
                device,
                parse_options(options, false)?,
            )
        }
        [mode, song, wav, options @ ..] if mode == "--export-song" => {
            export_song(Path::new(song), Path::new(wav), options)
        }
        [mode] if mode == "--list-devices" => list_devices(true),
        [mode, passive] if mode == "--list-devices" && passive == "--no-midi-ci" => {
            list_devices(false)
        }
        [mode, device, options @ ..] if mode == "--probe-pcm" => {
            let pairs = match options {
                [] => 1,
                [flag, n] if flag == "--pairs" => n.parse()?,
                _ => return Err(USAGE.into()),
            };
            println!(
                "{}",
                serde_json::to_string_pretty(&pcm_output::probe_playback_pairs(device, pairs)?)?
            );
            Ok(())
        }
        [mode, options @ ..] if mode == "--simulate" => simulate(parse_options(options, true)?),
        [mode, device, output, rate, channels, frames, rest @ ..] if mode == "--record-sample" => {
            use raspberry_pi_synth::hardware::capture::{CaptureFormat, record_clip_with_format};
            let format = match rest {
                [] => CaptureFormat::S16,
                [flag, encoding] if flag == "--pcm-format" && encoding == "s16" => {
                    CaptureFormat::S16
                }
                [flag, encoding] if flag == "--pcm-format" && encoding == "s32" => {
                    CaptureFormat::S32
                }
                _ => return Err(USAGE.into()),
            };
            let clip = record_clip_with_format(
                device,
                rate.parse()?,
                channels.parse()?,
                frames.parse()?,
                format,
            )
            .map_err(std::io::Error::other)?;
            clip.write_native_wav(output)?;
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
            clip.write_native_wav(output)?;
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
    use raspberry_pi_synth::hardware::panel::{self, Panel};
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
    fn piano_alsa_midi_renders_to_s32_pcm_at_48_and_384_khz() {
        for rate in [48_000, 384_000] {
            let encoding = Encoding::S32;
            let (pcm, config) = pcm_output::open(
                "null",
                Settings {
                    rate,
                    encoding,
                    period_override: Some(1024),
                },
            )
            .unwrap();
            assert_eq!((config.rate, config.period), (rate, 1024));

            let sound = SoundOptions {
                instrument: InstrumentKind::PianoCfx,
                ..SoundOptions::default()
            };
            let route = Route::new(RouteAddress::DEFAULT, rate, Patch::default(), sound).unwrap();
            let (mut renderer, mut sender) = Renderer::from_routes(rate, vec![route]);
            let start = Instant::now();
            let send_notes = |sender: &mut MidiSender, at, kind, velocity| {
                for note in 60..68 {
                    let event = Event::new(
                        kind,
                        &EvNote {
                            channel: 0,
                            note,
                            velocity,
                            off_velocity: 0,
                            duration: 0,
                        },
                    );
                    let message = midi_device::decode(&event, 0).unwrap();
                    if kind == EventType::Noteoff {
                        assert_eq!(message, Message::Midi1NoteOff { note, velocity });
                    }
                    sender.send(at, message);
                }
            };
            send_notes(&mut sender, start, EventType::Noteon, 96);

            let io = pcm.io_bytes();
            let mut xruns = 0;
            let mut mono = vec![0.0; config.period];
            let mut scratch = vec![[0.0; 2]; config.period];
            let mut stereo = vec![[0.0; 2]; config.period];
            let mut bytes = vec![0; config.period * encoding.frame_bytes()];
            for block in 0..16 {
                let at = start
                    + Duration::from_nanos(
                        (block * config.period as u64 * 1_000_000_000).div_ceil(u64::from(rate)),
                    );
                if block == 8 {
                    send_notes(&mut sender, at, EventType::Noteoff, 37);
                }
                let control = Event::new(
                    EventType::Controller,
                    &alsa::seq::EvCtrl {
                        channel: 0,
                        param: 64,
                        value: (block as i32 * 17) % 128,
                    },
                );
                sender.send(at, midi_device::decode(&control, 0).unwrap());
                renderer.render_stereo(at, &mut mono, &mut scratch, &mut stereo);
                assert!(stereo.iter().flatten().all(|sample| sample.is_finite()));
                encoding.stereo_frames_f64(&stereo, &mut bytes);
                assert!(bytes.iter().any(|&byte| byte != 0));
                write_block(&pcm, &io, &bytes, encoding, &mut xruns).unwrap();
            }
            assert_eq!(xruns, 0);
        }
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
