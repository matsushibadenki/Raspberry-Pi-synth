//! Validated, bounded stereo render plans for Synth v1 patch documents.

use std::io::{self, Read};
use std::path::Path;

use serde::Deserialize;

use crate::audio::StereoFrame;

use super::echo::{Echo, Mode};
use super::looper::Looper;
use super::ring::Ring;
use super::{DimensionChorus, SkyReverb};

const NODES: usize = 9;
const INPUT: usize = 0;
const MIXER: usize = 7;
const OUTPUT: usize = 8;
const RING_LATENCY: usize = 24;
const SILENCE: usize = NODES;
const MAX_DOCUMENT_BYTES: u64 = 65_536;
const MAX_GRAPH_BUFFER_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Deserialize)]
struct Document {
    version: u32,
    nodes: Vec<Node>,
    edges: Vec<Edge>,
}

#[derive(Deserialize)]
struct Node {
    kind: usize,
    settings: Settings,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Settings {
    enabled: bool,
    mode: u8,
    values: Vec<f32>,
    #[serde(default)]
    reverse: bool,
    #[serde(default)]
    half_speed: bool,
}

#[derive(Deserialize)]
struct Edge {
    from: usize,
    to: usize,
    port: Port,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Port {
    In,
    A,
    B,
}

/// Immutable topology and validated parameters, shareable across render routes.
pub struct EffectGraph {
    settings: [Settings; NODES],
    steps: Vec<PlanStep>,
}

#[derive(Clone, Copy)]
struct PlanStep {
    node: usize,
    a: usize,
    b: usize,
    align_a: usize,
    align_b: usize,
}

impl EffectGraph {
    /// Reads and compiles a Synth v1 patch file before starting playback.
    pub fn load(path: &Path) -> io::Result<Self> {
        let mut bytes = Vec::new();
        std::fs::File::open(path)?
            .take(MAX_DOCUMENT_BYTES + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_DOCUMENT_BYTES {
            return Err(invalid("effect graph exceeds 64 KiB"));
        }
        Self::decode(&bytes)
    }

    pub fn decode(bytes: &[u8]) -> io::Result<Self> {
        let mut document: Document = serde_json::from_slice(bytes)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        document.nodes.sort_unstable_by_key(|node| node.kind);
        if document.version != 1 || document.nodes.len() != NODES {
            return Err(invalid("expected a version 1 effect graph with nine nodes"));
        }
        for (id, node) in document.nodes.iter().enumerate() {
            let modes = [1, 3, 4, 4, 4, 4, 3, 1, 1][id];
            let controls = [0, 5, 5, 5, 5, 5, 5, 2, 0][id];
            if node.kind != id
                || node.settings.mode >= modes
                || node.settings.values.len() != controls
                || !node
                    .settings
                    .values
                    .iter()
                    .all(|value| (0.0..=1.0).contains(value))
            {
                return Err(invalid(format!("invalid effect node {id} or settings")));
            }
        }

        let mut inputs = [[SILENCE; 2]; NODES];
        for edge in document.edges {
            let port = match (&edge.port, edge.to) {
                (Port::A, MIXER) => 0,
                (Port::B, MIXER) => 1,
                (Port::In, 1..=6 | OUTPUT) => 0,
                _ => return Err(invalid("invalid effect input port")),
            };
            if edge.from >= OUTPUT || inputs[edge.to][port] != SILENCE {
                return Err(invalid("invalid effect source or occupied input port"));
            }
            inputs[edge.to][port] = edge.from;
        }

        let mut visited = [false; NODES + 1];
        visited[SILENCE] = true;
        let mut sorted = Vec::with_capacity(NODES);
        for _ in 0..NODES {
            let id = (0..NODES)
                .find(|&id| !visited[id] && inputs[id].iter().all(|&parent| visited[parent]))
                .ok_or_else(|| invalid("effect graph contains a cycle"))?;
            visited[id] = true;
            sorted.push(id);
        }
        let mut needed = [false; NODES + 1];
        needed[OUTPUT] = true;
        for &id in sorted.iter().rev() {
            if needed[id] {
                for parent in inputs[id] {
                    needed[parent] = true;
                }
            }
        }
        let settings: [Settings; NODES] = document
            .nodes
            .into_iter()
            .map(|node| node.settings)
            .collect::<Vec<_>>()
            .try_into()
            .ok()
            .expect("validated node count");
        let mut latency = [0; NODES + 1];
        let mut steps = Vec::with_capacity(NODES - 1);
        for id in sorted.into_iter().filter(|&id| needed[id] && id != INPUT) {
            let [a, b] = inputs[id];
            let mut align_a = 0;
            let mut align_b = 0;
            latency[id] = latency[a];
            if id == MIXER && a != SILENCE && b != SILENCE {
                latency[id] = latency[a].max(latency[b]);
                align_a = latency[id] - latency[a];
                align_b = latency[id] - latency[b];
            } else if id == MIXER && a == SILENCE {
                latency[id] = latency[b];
            }
            if id == 5 && settings[id].enabled && settings[id].values[4] > 0.0 && a != SILENCE {
                latency[id] += RING_LATENCY;
            }
            steps.push(PlanStep {
                node: id,
                a,
                b,
                align_a,
                align_b,
            });
        }
        Ok(Self { settings, steps })
    }

    /// Bounds aggregate graph history storage before opening playback streams.
    pub fn check_route_storage(&self, rate: u32, routes: usize) -> io::Result<()> {
        let seconds: f64 = self
            .steps
            .iter()
            .map(|step| {
                let settings = &self.settings[step.node];
                if !settings.enabled {
                    return 0.0;
                }
                // Upper bounds include delay interpolation and modulation headroom.
                match (step.node, settings.mode) {
                    (1, _) => 0.034,
                    (2, _) => 0.8,
                    (3, _) => 2.01,
                    (4, 3) => 12.0,
                    (4, 2) => 4.01,
                    (4, _) | (6, 2) => 2.01,
                    (6, _) => 0.034,
                    _ => 0.0,
                }
            })
            .sum();
        let estimate = (seconds * f64::from(rate) * size_of::<StereoFrame>() as f64).ceil() as u64;
        if estimate.saturating_mul(routes as u64) > MAX_GRAPH_BUFFER_BYTES {
            return Err(invalid(
                "effect graph exceeds the 256 MiB aggregate route buffer budget",
            ));
        }
        Ok(())
    }

    /// Creates independent processor state with all delay and recording buffers allocated.
    pub fn prepare(&self, rate: u32) -> io::Result<EffectRack> {
        if !(44_100..=384_000).contains(&rate) {
            return Err(invalid(
                "effect graph requires a sample rate from 44100 to 384000 Hz",
            ));
        }
        let mut steps = Vec::with_capacity(self.steps.len());
        let mut source: [usize; NODES + 1] = std::array::from_fn(|id| id);
        for &plan in &self.steps {
            let settings = &self.settings[plan.node];
            let processor = match (plan.node, settings.enabled) {
                (MIXER, _) => Processor::Mixer(Mixer {
                    gains: [settings.values[0], settings.values[1]],
                    a: Alignment::new(plan.align_a),
                    b: Alignment::new(plan.align_b),
                }),
                (OUTPUT, _) | (_, false) => Processor::Through,
                (node, true) => {
                    let values: [f32; 5] = settings
                        .values
                        .as_slice()
                        .try_into()
                        .expect("validated effect parameter count");
                    if values[4] == 0.0 && !matches!((node, settings.mode), (1 | 2, _) | (4, 3)) {
                        Processor::Through
                    } else {
                        match (node, settings.mode) {
                            (1, _) => Processor::Chorus(DimensionChorus::from_graph(
                                rate,
                                false,
                                settings.mode,
                                values,
                            )),
                            (2, _) => Processor::Reverb(Box::new(SkyReverb::from_graph(
                                rate,
                                settings.mode,
                                values,
                            ))),
                            (3, mode) => Processor::Echo(Echo::new(
                                rate,
                                [Mode::Digital, Mode::Tape, Mode::Bucket, Mode::PingPong]
                                    [mode as usize],
                                values,
                            )),
                            (4, 3) => Processor::Loop(Looper::new(
                                rate,
                                values[4],
                                settings.reverse,
                                settings.half_speed,
                            )),
                            (4, mode) => Processor::Echo(Echo::new(
                                rate,
                                [Mode::Digital, Mode::Tape, Mode::Reverse][mode as usize],
                                values,
                            )),
                            (5, _) => {
                                Processor::Ring(Box::new(Ring::new(rate, settings.mode, values)))
                            }
                            (6, 2) => Processor::Echo(Echo::new(
                                rate,
                                Mode::Dynamic,
                                [values[0], values[3], values[2], values[1], values[4]],
                            )),
                            (6, _) => Processor::Chorus(DimensionChorus::from_graph(
                                rate,
                                true,
                                settings.mode,
                                values,
                            )),
                            _ => unreachable!(),
                        }
                    }
                }
            };
            let a = source[plan.a];
            let b = source[plan.b];
            if matches!(processor, Processor::Through) {
                source[plan.node] = a;
            } else {
                steps.push(Step {
                    plan: PlanStep { a, b, ..plan },
                    processor,
                });
            }
        }
        Ok(EffectRack {
            steps: steps.into_boxed_slice(),
            output: source[OUTPUT],
            transport: [false; 3],
        })
    }
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

pub(super) fn blend(dry: StereoFrame, wet: StereoFrame, mix: f32) -> StereoFrame {
    [
        dry[0] + (wet[0] - dry[0]) * mix,
        dry[1] + (wet[1] - dry[1]) * mix,
    ]
}

struct Alignment {
    line: [StereoFrame; RING_LATENCY],
    length: usize,
    cursor: usize,
}

impl Alignment {
    fn new(length: usize) -> Self {
        Self {
            line: [[0.0; 2]; RING_LATENCY],
            length,
            cursor: 0,
        }
    }

    fn tick(&mut self, frame: StereoFrame) -> StereoFrame {
        if self.length == 0 {
            return frame;
        }
        let out = std::mem::replace(&mut self.line[self.cursor], frame);
        self.cursor += 1;
        if self.cursor == self.length {
            self.cursor = 0;
        }
        out
    }
}

struct Mixer {
    gains: [f32; 2],
    a: Alignment,
    b: Alignment,
}
enum Processor {
    Through,
    Chorus(DimensionChorus),
    Reverb(Box<SkyReverb>),
    Echo(Echo),
    Ring(Box<Ring>),
    Loop(Looper),
    Mixer(Mixer),
}
struct Step {
    plan: PlanStep,
    processor: Processor,
}

pub struct EffectRack {
    steps: Box<[Step]>,
    output: usize,
    transport: [bool; 3],
}

impl EffectRack {
    /// Applies MIDI loop transport, with rising-edge detection for commands.
    pub fn apply_control(&mut self, number: u8, value: crate::midi::ControlValue) {
        let on = value.is_on();
        if let 102..=104 = number {
            let was_on = std::mem::replace(&mut self.transport[usize::from(number - 102)], on);
            if !on || was_on {
                return;
            }
        }
        for step in &mut self.steps {
            match (&mut step.processor, number) {
                (Processor::Loop(looper), 102..=106) => looper.transport(number, on),
                (Processor::Reverb(reverb), 91) => {
                    reverb.set_mix(value.unit());
                }
                (Processor::Chorus(chorus), 93) if step.plan.node == 1 => {
                    chorus.set_mix(value.unit());
                }
                _ => {}
            }
        }
    }

    pub fn release_controls(&mut self) {
        self.transport.fill(false);
    }

    pub fn reset(&mut self) {
        self.release_controls();
        for step in &mut self.steps {
            match &mut step.processor {
                Processor::Through => {}
                Processor::Chorus(effect) => effect.reset(),
                Processor::Reverb(effect) => effect.reset(),
                Processor::Echo(effect) => effect.reset(),
                Processor::Ring(effect) => effect.reset(),
                Processor::Loop(effect) => effect.reset(),
                Processor::Mixer(mixer) => {
                    mixer.a = Alignment::new(step.plan.align_a);
                    mixer.b = Alignment::new(step.plan.align_b);
                }
            }
        }
    }

    pub fn is_passthrough(&self) -> bool {
        self.output == INPUT && self.steps.is_empty()
    }

    /// Processes a stereo slice without graph traversal, allocation or synchronization.
    pub fn process(&mut self, frames: &mut [StereoFrame]) {
        if self.is_passthrough() {
            return;
        }
        let mut values = [[0.0; 2]; NODES + 1];
        for frame in frames {
            values[INPUT] = *frame;
            for step in &mut self.steps {
                let mut a = values[step.plan.a];
                values[step.plan.node] = match &mut step.processor {
                    Processor::Through => a,
                    Processor::Chorus(effect) => {
                        effect.process(std::slice::from_mut(&mut a));
                        a
                    }
                    Processor::Reverb(effect) => {
                        effect.process(std::slice::from_mut(&mut a));
                        a
                    }
                    Processor::Echo(effect) => effect.process(a),
                    Processor::Ring(effect) => effect.process(a),
                    Processor::Loop(effect) => effect.process(a),
                    Processor::Mixer(mixer) => {
                        let a = mixer.a.tick(a);
                        let b = mixer.b.tick(values[step.plan.b]);
                        let [x, y] = mixer.gains;
                        [x * a[0] + y * b[0], x * a[1] + y * b[1]]
                    }
                };
            }
            *frame =
                values[self.output].map(|sample| if sample.is_finite() { sample } else { 0.0 });
        }
    }
}
