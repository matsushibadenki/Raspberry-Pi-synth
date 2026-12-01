//! Fixed-capacity stereo loop transport for the Echo / Pedal node.

use crate::{audio::StereoFrame, ramp::Ramp};

#[derive(Clone, Copy, PartialEq)]
enum State {
    Empty,
    Record,
    Play,
    Overdub,
    Stop,
}

pub(super) struct Looper {
    frames: Vec<StereoFrame>,
    len: usize,
    position: f64,
    state: State,
    reverse: bool,
    half_speed: bool,
    rate: u32,
    mix: f64,
    wet: Ramp,
    seam: Ramp,
    last_wet: StereoFrame,
    seam_offset: StereoFrame,
    wrapped: bool,
}

impl Looper {
    pub(super) fn buffer_bytes(&self) -> usize {
        self.frames.capacity() * size_of::<StereoFrame>()
    }

    pub(super) fn new(
        rate: u32,
        mix: f32,
        reverse: bool,
        half_speed: bool,
    ) -> std::io::Result<Self> {
        Ok(Self {
            frames: super::rack::buffer(rate as usize * 12)?,
            len: 0,
            position: 0.0,
            state: State::Empty,
            reverse,
            half_speed,
            rate,
            mix: mix.into(),
            wet: Ramp::new(0.0),
            seam: Ramp::new(0.0),
            last_wet: [0.0; 2],
            seam_offset: [0.0; 2],
            wrapped: false,
        })
    }

    pub(super) fn set_mix(&mut self, unit: f64) {
        self.mix = unit;
        if matches!(self.state, State::Play | State::Overdub) {
            self.wet.set(unit, self.rate.div_ceil(100));
        }
    }

    pub(super) fn retarget(
        &mut self,
        next: &Self,
        mix_changed: bool,
        reverse_changed: bool,
        speed_changed: bool,
    ) {
        if mix_changed {
            self.set_mix(next.mix);
        }
        if reverse_changed {
            self.reverse = next.reverse;
        }
        if speed_changed {
            self.half_speed = next.half_speed;
        }
    }

    pub(super) fn reset(&mut self) {
        self.len = 0;
        self.position = 0.0;
        self.state = State::Empty;
        self.wet = Ramp::new(0.0);
        self.seam = Ramp::new(0.0);
        self.last_wet = [0.0; 2];
        self.wrapped = false;
    }

    pub(super) fn transport(&mut self, number: u8, on: bool) {
        match number {
            102 if on => match self.state {
                State::Empty => self.state = State::Record,
                State::Record => self.play(),
                State::Play => self.state = State::Overdub,
                State::Overdub => self.state = State::Play,
                State::Stop => self.play(),
            },
            103 if on => match self.state {
                State::Record => self.play(),
                State::Play | State::Overdub => {
                    self.state = State::Stop;
                    self.wet.set(0.0, self.rate.div_ceil(200));
                }
                _ => {}
            },
            104 if on => self.reset(),
            105 => self.reverse = on,
            106 => self.half_speed = on,
            _ => {}
        }
    }

    fn play(&mut self) {
        if self.len == 0 {
            self.state = State::Empty;
            return;
        }
        self.state = State::Play;
        self.wet.set(self.mix, self.rate.div_ceil(200));
    }

    pub(super) fn process(&mut self, dry: StereoFrame) -> StereoFrame {
        if self.state == State::Record {
            self.frames[self.len] = dry;
            self.len += 1;
            if self.len == self.frames.len() {
                self.play();
            }
            return dry;
        }
        if self.len == 0 || (self.state == State::Stop && self.wet.value == 0.0) {
            return dry;
        }
        let i = self.position as usize;
        let next = if i + 1 == self.len { 0 } else { i + 1 };
        let fraction = (self.position - i as f64) as f32;
        let mut wet = super::rack::blend(self.frames[i], self.frames[next], fraction);
        if self.wrapped {
            self.wrapped = false;
            self.seam_offset = std::array::from_fn(|ch| self.last_wet[ch] - wet[ch]);
            self.seam = Ramp::new(1.0);
            self.seam.set(
                0.0,
                self.rate.div_ceil(1_000).min((self.len / 4).max(1) as u32),
            );
        }
        let seam = self.seam.value as f32;
        self.seam.tick();
        for (sample, offset) in wet.iter_mut().zip(self.seam_offset) {
            *sample += seam * offset;
        }
        self.last_wet = wet;
        let speed = if self.half_speed { 0.5 } else { 1.0 };
        if self.state == State::Overdub {
            // Apply half as much gain per visit when a frame is visited twice.
            let keep = if self.half_speed { 0.99 } else { 0.98 };
            self.frames[i] = std::array::from_fn(|ch| {
                (self.frames[i][ch] * keep + dry[ch] * (0.6 * speed as f32)).clamp(-4.0, 4.0)
            });
        }
        self.position += if self.reverse { -speed } else { speed };
        if self.position < 0.0 {
            self.position += self.len as f64;
            self.wrapped = true;
        }
        if self.position >= self.len as f64 {
            self.position -= self.len as f64;
            self.wrapped = true;
        }
        super::rack::blend(dry, wet, self.wet.tick() as f32)
    }
}
