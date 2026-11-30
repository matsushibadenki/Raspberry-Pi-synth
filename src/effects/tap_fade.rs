//! Crossfades read positions while retaining the latest pending destination.

use crate::ramp::Ramp;

pub(super) struct TapFade<T> {
    current: T,
    next: T,
    pub(super) target: T,
    mix: Ramp,
}

impl<T: Copy + PartialEq> TapFade<T> {
    pub(super) fn new(tap: T) -> Self {
        Self {
            current: tap,
            next: tap,
            target: tap,
            mix: Ramp::new(0.0),
        }
    }

    pub(super) fn tick(&mut self, frames: u32) -> (T, Option<(T, f32)>) {
        if self.current == self.next && self.current != self.target {
            self.next = self.target;
            self.mix = Ramp::new(0.0);
            self.mix.set(1.0, frames);
        }
        let current = self.current;
        if current == self.next {
            return (current, None);
        }
        let mix = self.mix.tick() as f32;
        if mix == 1.0 {
            self.current = self.next;
        }
        (current, Some((self.next, mix)))
    }
}
