//! MIDI 1.0 zone controls for the shared polyphonic voice pool.
use super::{Envelope, NoteOrder, PolySynth, Ramp};
use crate::midi::{ControlValue, MemberEvent, MemberExpression, MpeZone, centered};

#[derive(Clone, Copy)]
pub(super) struct Rpn {
    msb: u8,
    lsb: u8,
}

impl Default for Rpn {
    fn default() -> Self {
        Self { msb: 127, lsb: 127 }
    }
}

impl Rpn {
    fn data(&mut self, cc: u8, value: u8) -> Option<(u8, u8)> {
        match cc {
            101 => self.msb = value,
            100 => self.lsb = value,
            98 | 99 => *self = Self::default(),
            6 if self.msb == 0 => return Some((self.lsb, value)),
            _ => {}
        }
        None
    }
}

#[derive(Clone, Copy)]
struct Controls {
    bend: f64,
    brightness: f64,
    gain: f64,
}

impl Default for Controls {
    fn default() -> Self {
        Self {
            bend: 1.0,
            brightness: 1.0,
            gain: 1.0,
        }
    }
}

pub(super) struct Member {
    controls: Controls,
    wheel: i16,
    timbre: u8,
    pressure: u8,
    pub(super) playback_range: Option<u8>,
    rpn: Rpn,
    pub(super) notes: [NoteOrder; 128],
}

impl Default for Member {
    fn default() -> Self {
        Self {
            controls: Controls::default(),
            wheel: 0,
            timbre: 64,
            pressure: 0,
            playback_range: None,
            rpn: Rpn::default(),
            notes: [NoteOrder::default(); 128],
        }
    }
}

impl Member {
    pub(super) fn reset(&mut self) {
        self.notes.fill(NoteOrder::default());
        self.controls = Controls::default();
        self.wheel = 0;
        self.timbre = 64;
        self.pressure = 0;
        self.playback_range = None;
        self.rpn = Rpn::default();
    }
}

pub(super) struct VoiceExpression {
    pub(super) member: usize,
    pub(super) bend: Ramp,
    pub(super) filter: Ramp,
    pub(super) gain: Ramp,
    brightness: f64,
}

impl VoiceExpression {
    pub(super) fn new(member: usize, state: &Member, rate: f64, cutoff: f64, analog: bool) -> Self {
        let controls = state.controls;
        Self {
            member,
            bend: Ramp::new(controls.bend),
            filter: Ramp::new(PolySynth::filter_coefficient(
                rate,
                cutoff * controls.brightness,
                analog,
            )),
            gain: Ramp::new(controls.gain),
            brightness: controls.brightness,
        }
    }

    pub(super) fn set_cutoff(&mut self, rate: f64, cutoff: f64, analog: bool, frames: u32) {
        self.filter.set(
            PolySynth::filter_coefficient(rate, cutoff * self.brightness, analog),
            frames,
        );
    }
}

fn bend_ratio(wheel: i16, semitones: u8) -> f64 {
    let unit = centered(
        f64::from(wheel.clamp(-8192, 8191)) + 8192.0,
        8192.0,
        16383.0,
    );
    (f64::from(semitones) * unit / 12.0).exp2()
}

impl PolySynth {
    /// Configure 1–15 lower-zone members at startup, or zero to disable MPE.
    /// This operation allocates note tracking storage and clears existing voices.
    pub fn enable_mpe_lower(&mut self, members: u8) -> bool {
        self.prepare_mpe_lower(members, if members == 0 { 0 } else { 15 })
    }

    /// Preallocate up to the first occupied channel before playback starts.
    pub fn prepare_mpe_lower(&mut self, initial: u8, capacity: u8) -> bool {
        self.prepare_mpe_zone(MpeZone::Lower, initial, capacity)
    }

    pub fn prepare_mpe_zone(&mut self, zone: MpeZone, initial: u8, capacity: u8) -> bool {
        if capacity > 15 || initial > capacity {
            return false;
        }
        self.reset_voices();
        self.members = (0..capacity).map(|_| Member::default()).collect();
        self.mpe_zone = zone;
        self.mpe_limit = capacity;
        self.active_members = initial;
        self.manager_range = 2;
        self.member_range = 48;
        self.rejected_zones = 0;
        true
    }

    pub fn mpe_zone(&self) -> Option<MpeZone> {
        (!self.members.is_empty()).then_some(self.mpe_zone)
    }

    pub fn mpe_lower_members(&self) -> u8 {
        if self.mpe_zone == MpeZone::Lower {
            self.active_members
        } else {
            0
        }
    }

    /// Reserve the other manager and its active members in a shared MIDI group.
    pub fn set_mpe_peer_members(&mut self, members: u8) {
        self.mpe_limit = self.mpe_capacity().min(14u8.saturating_sub(members));
    }

    pub fn mpe_limit(&self) -> u8 {
        self.mpe_limit
    }

    pub fn mpe_members(&self) -> u8 {
        self.active_members
    }
    pub fn mpe_capacity(&self) -> u8 {
        self.members.len() as u8
    }
    pub fn mpe_bend_ranges(&self) -> (u8, u8) {
        (self.manager_range, self.member_range)
    }
    pub fn mpe_rejected_zones(&self) -> u64 {
        self.rejected_zones
    }

    pub(crate) fn manager_control(&mut self, cc: u8, value: u8) {
        if self.members.is_empty() {
            return;
        }
        match self.manager_rpn.data(cc, value) {
            Some((6, count)) => self.resize_zone(count),
            Some((0, range)) if self.active_members != 0 && range <= 96 => {
                self.set_ranges(range, self.member_range);
            }
            _ => {}
        }
    }

    fn resize_zone(&mut self, count: u8) {
        if count > self.mpe_limit {
            self.rejected_zones = self.rejected_zones.saturating_add(1);
            return;
        }
        let old = self.active_members;
        // Reset just the channels changing ownership, even with the pedal down.
        for member in &mut self.members[usize::from(old.min(count))..usize::from(old.max(count))] {
            member.reset();
        }
        if old != count {
            for voice in self.voices.iter_mut().filter_map(|s| s.voice.as_mut()) {
                let leaving = match &voice.expression {
                    Some(expr) => (usize::from(count)..usize::from(old)).contains(&expr.member),
                    None => old == 0 || count == 0,
                };
                if leaving {
                    self.order += 1;
                    voice.pedal_held = false;
                    voice.release(self.fade_frames, self.fade_frames, self.order);
                }
            }
            if old == 0 || count == 0 {
                self.notes.fill(NoteOrder::default());
                self.sustain_pedal = false;
                self.set_bend_ratio(0.0);
            }
        }
        self.active_members = count;
        self.set_ranges(2, 48);
    }

    fn set_ranges(&mut self, manager: u8, members: u8) {
        if (manager, members) == self.mpe_bend_ranges() {
            return;
        }
        self.manager_range = manager;
        let member_changed = self.member_range != members;
        self.member_range = members;
        self.set_bend_ratio(self.manager_wheel);
        if member_changed {
            for member in &mut self.members[..usize::from(self.active_members)] {
                member.playback_range = None;
                member.controls.bend = bend_ratio(member.wheel, members);
            }
            for voice in self
                .voices
                .iter_mut()
                .filter_map(|slot| slot.voice.as_mut())
            {
                if let Some(expr) = &mut voice.expression
                    && !voice.pedal_held
                    && !matches!(voice.envelope, Envelope::Release { .. })
                {
                    expr.bend
                        .set(self.members[expr.member].controls.bend, self.fade_frames);
                }
            }
        }
        self.update_saw_tables();
    }

    pub(crate) fn reset_member_controllers(&mut self) {
        self.manager_rpn = Rpn::default();
        for number in 1..=self.active_members {
            self.apply_member(
                self.mpe_zone.member_channel(number),
                MemberEvent::ResetControllers,
            );
        }
    }

    /// Zone-relative member number, from one at either edge of the keyboard.
    pub fn member_expression(&self, number: u8) -> Option<MemberExpression> {
        if !(1..=self.active_members).contains(&number) {
            return None;
        }
        let state = &self.members[usize::from(number - 1)];
        Some(MemberExpression {
            bend: state.wheel,
            bend_range: state.playback_range.unwrap_or(self.member_range),
            timbre: state.timbre,
            pressure: state.pressure,
        })
    }

    /// Applies one recorded control point to an independent playback voice.
    pub fn set_member_expression(&mut self, number: u8, value: MemberExpression) {
        let Some(old) = self.member_expression(number) else {
            return;
        };
        if !value.is_valid() || old == value {
            return;
        }
        let index = usize::from(number - 1);
        let member = &mut self.members[index];
        member.playback_range = Some(value.bend_range);
        member.wheel = value.bend;
        member.timbre = value.timbre;
        member.pressure = value.pressure;
        member.controls = Controls {
            bend: bend_ratio(value.bend, value.bend_range),
            brightness: (3.0 * ControlValue::Midi1(value.timbre).bipolar()).exp2(),
            gain: 1.0 + ControlValue::Midi1(value.pressure).unit(),
        };
        self.update_member_voices(index);
        if old.bend_range != value.bend_range {
            self.update_saw_tables();
        }
    }

    pub fn member_note_on_16(&mut self, number: u8, note: u8, velocity: u16) {
        if (1..=self.active_members).contains(&number) && note < 128 {
            self.start_voice(
                note,
                f64::from(velocity) / 65535.0,
                Some(usize::from(number - 1)),
            );
        }
    }

    pub(crate) fn apply_member(&mut self, channel: u8, event: MemberEvent) {
        let number = self.mpe_zone.member_number(channel);
        if channel > 15 || number == 0 || number > self.active_members {
            return;
        }
        let index = usize::from(number - 1);
        let member = &mut self.members[index];
        match event {
            MemberEvent::NoteOn { note, velocity: 0 } | MemberEvent::NoteOff(note) => {
                self.release_note(note, Some(index));
                return;
            }
            MemberEvent::NoteOn { note, velocity } => {
                if note <= 127 && velocity <= 127 {
                    self.start_voice(note, f64::from(velocity) / 127.0, Some(index));
                }
                return;
            }
            MemberEvent::AllNotesOff | MemberEvent::AllSoundOff => {
                member.notes.fill(NoteOrder::default());
                let mod_release = self.mod_release_frames();
                for slot in &mut self.voices {
                    let Some(voice) = &mut slot.voice else {
                        continue;
                    };
                    if !voice
                        .expression
                        .as_ref()
                        .is_some_and(|expr| expr.member == index)
                    {
                        continue;
                    }
                    if event == MemberEvent::AllSoundOff {
                        slot.voice = None;
                    } else if !matches!(voice.envelope, Envelope::Release { .. }) {
                        if self.sustain_pedal {
                            voice.pedal_held = true;
                        } else {
                            self.order += 1;
                            voice.release(self.release_frames, mod_release, self.order);
                        }
                    }
                }
                return;
            }
            MemberEvent::RegisteredControl { number, value } => {
                if let Some((0, range)) = member.rpn.data(number, value)
                    && range <= 96
                {
                    self.set_ranges(self.manager_range, range);
                }
                return;
            }
            MemberEvent::Bend(value) => {
                member.wheel = value;
                member.controls.bend =
                    bend_ratio(value, member.playback_range.unwrap_or(self.member_range));
            }
            MemberEvent::Timbre(value) => {
                member.timbre = value;
                member.controls.brightness = (3.0 * ControlValue::Midi1(value).bipolar()).exp2();
            }
            MemberEvent::Pressure(value) => {
                member.pressure = value;
                member.controls.gain = 1.0 + ControlValue::Midi1(value).unit()
            }
            MemberEvent::ResetControllers => {
                member.controls = Controls::default();
                member.wheel = 0;
                member.timbre = 64;
                member.pressure = 0;
                member.playback_range = None;
                member.rpn = Rpn::default();
            }
        }

        self.update_member_voices(index);
    }

    fn update_member_voices(&mut self, index: usize) {
        // Released and pedal-held voices keep the expression of the lifted key.
        // A reused member can therefore start a new note without bending its tail.
        let controls = self.members[index].controls;
        for voice in self
            .voices
            .iter_mut()
            .filter_map(|slot| slot.voice.as_mut())
        {
            let Some(expr) = &mut voice.expression else {
                continue;
            };
            if expr.member != index
                || voice.pedal_held
                || matches!(voice.envelope, Envelope::Release { .. })
            {
                continue;
            }
            expr.bend.set(controls.bend, self.fade_frames);
            expr.gain.set(controls.gain, self.smooth_frames);
            if expr.brightness != controls.brightness {
                expr.brightness = controls.brightness;
                expr.set_cutoff(
                    self.sample_rate,
                    self.parameters.cutoff_hz,
                    self.analog,
                    self.smooth_frames,
                );
            }
        }
    }
}
