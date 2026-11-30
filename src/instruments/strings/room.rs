//! Four feedback delays mixed into the stereo room return.
use super::smoothing;

pub(super) struct Room {
    lines: [Delay; 4],
    damping: f32,
}

impl Room {
    pub(super) fn new(rate: f32) -> Self {
        Self {
            lines: [0.0271, 0.0337, 0.0419, 0.0533].map(|seconds| Delay::new(rate, seconds)),
            damping: smoothing(rate, 0.00013),
        }
    }

    pub(super) fn clear(&mut self) {
        for line in &mut self.lines {
            line.clear();
        }
    }

    pub(super) fn render(&mut self, [left, right]: [f32; 2], reverb: f32) -> [f32; 2] {
        let [a, b, c, d] = self.lines.each_mut().map(|line| line.tap(self.damping));
        self.lines[0].push(left + (a + b + c + d) * 0.34);
        self.lines[1].push(right + (a - b + c - d) * 0.34);
        self.lines[2].push(left + (a + b - c - d) * 0.34);
        self.lines[3].push(right + (a - b - c + d) * 0.34);
        let wet = reverb * 0.26;
        [left + (a + d) * wet, right + (b + c) * wet]
    }
}

struct Delay {
    samples: Vec<f32>,
    index: usize,
    filtered: f32,
}

impl Delay {
    fn new(rate: f32, seconds: f32) -> Self {
        Self {
            samples: vec![0.0; (rate * seconds).round() as usize],
            index: 0,
            filtered: 0.0,
        }
    }

    fn tap(&mut self, damping: f32) -> f32 {
        self.filtered += (self.samples[self.index] - self.filtered) * damping;
        self.filtered
    }

    fn push(&mut self, sample: f32) {
        self.samples[self.index] = sample;
        self.index += 1;
        if self.index == self.samples.len() {
            self.index = 0;
        }
    }

    fn clear(&mut self) {
        self.samples.fill(0.0);
        self.filtered = 0.0;
        self.index = 0;
    }
}
