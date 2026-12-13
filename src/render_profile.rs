//! CPU and wall-time accounting for the offline Linux renderer benchmark.

use serde::{Serialize, Serializer};
use std::{
    cell::{Cell, RefCell},
    fs::File,
    ops::AddAssign,
    os::unix::fs::FileExt,
    time::Instant,
};

#[derive(Default)]
pub(super) struct Times {
    pub(super) midi: Elapsed,
    pub(super) instrument: Elapsed,
    pub(super) vocoder: Elapsed,
    pub(super) longest_instrument_span: Elapsed,
    pub(super) longest_vocoder_span: Elapsed,
    pub(super) instrument_spans: SpanLog,
    pub(super) vocoder_spans: SpanLog,
    route: Elapsed,
}

#[derive(Default, Serialize)]
pub(super) struct WallTimes {
    pub(super) midi_ns: u64,
    pub(super) instrument_ns: u64,
    pub(super) vocoder_ns: u64,
    #[serde(skip)]
    route_ns: u64,
}

#[derive(Clone, Copy, Default, Serialize)]
struct SpanSample {
    frames: usize,
    #[serde(flatten)]
    elapsed: Elapsed,
}

#[derive(Clone, Default)]
pub(super) struct SpanLog {
    samples: [SpanSample; 32],
    len: usize,
    dropped: usize,
}

impl SpanLog {
    fn push(&mut self, frames: usize, elapsed: Elapsed) {
        if let Some(sample) = self.samples.get_mut(self.len) {
            *sample = SpanSample { frames, elapsed };
            self.len += 1;
        } else {
            self.dropped += 1;
        }
    }
}

impl Serialize for SpanLog {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Log<'a> {
            samples: &'a [SpanSample],
            dropped: usize,
        }
        Log {
            samples: &self.samples[..self.len],
            dropped: self.dropped,
        }
        .serialize(serializer)
    }
}

#[derive(Clone, Copy, Default, Serialize)]
pub(super) struct Elapsed {
    pub(super) cpu_ns: u64,
    pub(super) wall_ns: u64,
}

impl Elapsed {
    pub(super) fn saturating_sub(self, other: Self) -> Self {
        Self {
            cpu_ns: self.cpu_ns.saturating_sub(other.cpu_ns),
            wall_ns: self.wall_ns.saturating_sub(other.wall_ns),
        }
    }
}

impl AddAssign for Elapsed {
    fn add_assign(&mut self, other: Self) {
        self.cpu_ns += other.cpu_ns;
        self.wall_ns += other.wall_ns;
    }
}

#[derive(Clone, Copy, Serialize)]
pub(super) struct GuestScheduler {
    pub(super) runtime_ns: u64,
    pub(super) runqueue_wait_ns: u64,
    pub(super) slices: u64,
}

impl GuestScheduler {
    pub(super) fn read(file: &File) -> Option<Self> {
        let mut buffer = [0; 96];
        let len = file.read_at(&mut buffer, 0).ok()?;
        let mut values = std::str::from_utf8(&buffer[..len])
            .ok()?
            .split_ascii_whitespace();
        Some(Self {
            runtime_ns: values.next()?.parse().ok()?,
            runqueue_wait_ns: values.next()?.parse().ok()?,
            slices: values.next()?.parse().ok()?,
        })
    }

    pub(super) fn delta_since(self, before: Self) -> Self {
        Self {
            runtime_ns: self.runtime_ns.saturating_sub(before.runtime_ns),
            runqueue_wait_ns: self
                .runqueue_wait_ns
                .saturating_sub(before.runqueue_wait_ns),
            slices: self.slices.saturating_sub(before.slices),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Stamp {
    wall: Instant,
    cpu_ns: u64,
}

impl Stamp {
    pub(super) fn now() -> Self {
        Self {
            wall: Instant::now(),
            cpu_ns: cpu_ns(),
        }
    }

    pub(super) fn elapsed(self) -> Elapsed {
        Elapsed {
            cpu_ns: cpu_ns() - self.cpu_ns,
            wall_ns: self.wall.elapsed().as_nanos() as u64,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Stage {
    Midi,
    Route,
    Instrument,
    Vocoder,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Off,
    Wall,
    Detailed,
}

thread_local! {
    static MODE: Cell<Mode> = const { Cell::new(Mode::Off) };
    static TOTALS: RefCell<Times> = RefCell::new(Times::default());
    static WALL_TOTALS: RefCell<WallTimes> = RefCell::new(WallTimes::default());
}

pub(super) fn start(mode: Mode) {
    match mode {
        Mode::Off => (),
        Mode::Wall => {
            WALL_TOTALS.replace(WallTimes::default());
        }
        Mode::Detailed => {
            TOTALS.replace(Times::default());
        }
    }
    MODE.set(mode);
}

pub(super) fn finish() -> Times {
    MODE.set(Mode::Off);
    TOTALS.take()
}

pub(super) fn finish_wall() -> WallTimes {
    MODE.set(Mode::Off);
    WALL_TOTALS.take()
}

pub(super) fn cpu_ns() -> u64 {
    let mut timestamp = std::mem::MaybeUninit::uninit();
    // Linux initializes the timespec on success.
    assert_eq!(
        unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, timestamp.as_mut_ptr()) },
        0
    );
    let timestamp = unsafe { timestamp.assume_init() };
    timestamp.tv_sec as u64 * 1_000_000_000 + timestamp.tv_nsec as u64
}

pub(super) struct Span {
    stage: Stage,
    frames: usize,
    clock: SpanClock,
}

enum SpanClock {
    Detailed {
        start: Stamp,
        previous_routes: Elapsed,
    },
    Wall {
        start: Instant,
        previous_routes_ns: u64,
    },
}

pub(super) fn span(stage: Stage) -> Option<Span> {
    span_frames(stage, 0)
}

pub(super) fn span_frames(stage: Stage, frames: usize) -> Option<Span> {
    let clock = match MODE.get() {
        Mode::Off => return None,
        Mode::Detailed => SpanClock::Detailed {
            previous_routes: TOTALS.with_borrow(|times| times.route),
            start: Stamp::now(),
        },
        Mode::Wall => SpanClock::Wall {
            previous_routes_ns: WALL_TOTALS.with_borrow(|times| times.route_ns),
            start: Instant::now(),
        },
    };
    Some(Span {
        stage,
        frames,
        clock,
    })
}

impl Drop for Span {
    fn drop(&mut self) {
        let (elapsed, previous_routes) = match self.clock {
            SpanClock::Wall {
                start,
                previous_routes_ns,
            } => {
                let elapsed = start.elapsed().as_nanos() as u64;
                WALL_TOTALS.with_borrow_mut(|times| match self.stage {
                    Stage::Midi => {
                        let render_ns = times.route_ns.saturating_sub(previous_routes_ns);
                        times.midi_ns += elapsed.saturating_sub(render_ns);
                    }
                    Stage::Route => times.route_ns += elapsed,
                    Stage::Instrument => times.instrument_ns += elapsed,
                    Stage::Vocoder => times.vocoder_ns += elapsed,
                });
                return;
            }
            SpanClock::Detailed {
                start,
                previous_routes,
            } => (start.elapsed(), previous_routes),
        };
        TOTALS.with_borrow_mut(|times| {
            match self.stage {
                Stage::Midi => {
                    // Event dispatch renders routes up to the event timestamp.
                    let render_time = times.route.saturating_sub(previous_routes);
                    times.midi += elapsed.saturating_sub(render_time);
                }
                Stage::Route => times.route += elapsed,
                Stage::Instrument => {
                    times.instrument += elapsed;
                    times.instrument_spans.push(self.frames, elapsed);
                    if elapsed.wall_ns > times.longest_instrument_span.wall_ns {
                        times.longest_instrument_span = elapsed;
                    }
                }
                Stage::Vocoder => {
                    times.vocoder += elapsed;
                    times.vocoder_spans.push(self.frames, elapsed);
                    if elapsed.wall_ns > times.longest_vocoder_span.wall_ns {
                        times.longest_vocoder_span = elapsed;
                    }
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wall_and_detailed_counters_are_reset_between_blocks() {
        start(Mode::Wall);
        {
            let _midi = span(Stage::Midi);
            let _route = span(Stage::Route);
            drop(span_frames(Stage::Instrument, 64));
            drop(span_frames(Stage::Vocoder, 64));
        }
        let wall = finish_wall();
        assert!(wall.instrument_ns + wall.vocoder_ns <= wall.route_ns);
        assert!(span(Stage::Instrument).is_none());

        start(Mode::Detailed);
        drop(span_frames(Stage::Instrument, 64));
        let detailed = finish();
        assert_eq!(detailed.instrument_spans.len, 1);
        assert_eq!(detailed.instrument_spans.samples[0].frames, 64);
        assert_eq!(detailed.vocoder_spans.len, 0);
        assert!(span(Stage::Instrument).is_none());

        start(Mode::Wall);
        let fresh = finish_wall();
        assert_eq!(
            [fresh.midi_ns, fresh.instrument_ns, fresh.vocoder_ns],
            [0; 3]
        );
    }
}
