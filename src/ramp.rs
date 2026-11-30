#[derive(Clone, Copy)]
pub(crate) struct Ramp {
    pub(crate) value: f64,
    pub(crate) target: f64,
    step: f64,
    remaining: u32,
}

impl Ramp {
    pub(crate) fn new(value: f64) -> Self {
        Self {
            value,
            target: value,
            step: 0.0,
            remaining: 0,
        }
    }

    pub(crate) fn set(&mut self, target: f64, frames: u32) {
        if self.target != target {
            self.target = target;
            self.step = (target - self.value) / frames as f64;
            self.remaining = frames;
        }
    }

    pub(crate) fn advance(&mut self, frames: usize) {
        if frames >= self.remaining as usize {
            self.remaining = 0;
            self.value = self.target;
        } else {
            self.remaining -= frames as u32;
            self.value += self.step * frames as f64;
        }
    }

    pub(crate) fn tick(&mut self) -> f64 {
        if self.remaining > 0 {
            self.remaining -= 1;
            self.value = if self.remaining == 0 {
                self.target
            } else {
                self.value + self.step
            };
        }
        self.value
    }
}
