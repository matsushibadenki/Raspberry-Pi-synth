#[derive(Clone, Copy)]
pub(crate) struct Ramp {
    pub(crate) value: f32,
    pub(crate) target: f32,
    step: f32,
    remaining: u32,
}

impl Ramp {
    pub(crate) fn new(value: f32) -> Self {
        Self {
            value,
            target: value,
            step: 0.0,
            remaining: 0,
        }
    }

    pub(crate) fn set(&mut self, target: f32, frames: u32) {
        if self.target != target {
            self.target = target;
            self.step = (target - self.value) / frames as f32;
            self.remaining = frames;
        }
    }

    pub(crate) fn tick(&mut self) -> f32 {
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
