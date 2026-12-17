//! Reduced grand action in hammer-head coordinates. Zero is the string plane.
//! MIDI note-on is treated as the approach to let-off. Key return is inferred
//! from note-off timing and velocity.

const CHECK_POSITION: f64 = -0.011;
const REPETITION_POSITION: f64 = -0.0032;
const REST_POSITION: f64 = -0.045;
const GRAVITY: f64 = 9.81;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Rest,
    RepetitionDrive,
    Flight,
    Contact,
    Rebound,
    Checked,
    Return,
}

pub(crate) struct Action {
    phase: Phase,
    position: f64,
    velocity: f64,
    bend: f64,
    bend_velocity: f64,
    shank_omega: f64,
    let_off: f64,
    elapsed: f64,
    return_time: f64,
    drive_start: f64,
    drive_time: f64,
    launch_velocity: f64,
    check_level: f64,
}

impl Action {
    pub(crate) fn new(register: f64) -> Self {
        Self {
            phase: Phase::Rest,
            position: REST_POSITION,
            velocity: 0.0,
            bend: 0.0,
            bend_velocity: 0.0,
            shank_omega: std::f64::consts::TAU * (115.0 + 80.0 * register),
            let_off: 0.0016 - 0.00045 * register,
            elapsed: 0.0,
            return_time: 0.036,
            drive_start: 0.0,
            drive_time: 0.0,
            launch_velocity: 0.0,
            check_level: 0.0,
        }
    }

    pub(crate) fn reset(&mut self) {
        self.phase = Phase::Rest;
        self.position = REST_POSITION;
        self.velocity = 0.0;
        self.bend = 0.0;
        self.bend_velocity = 0.0;
        self.elapsed = 0.0;
    }

    pub(crate) fn moving(&self) -> bool {
        !matches!(self.phase, Phase::Rest | Phase::Checked)
    }

    pub(crate) fn driving(&self) -> bool {
        self.phase == Phase::RepetitionDrive
    }

    pub(crate) fn at_let_off(&self) -> bool {
        self.phase == Phase::Flight && self.elapsed == 0.0
    }

    /// A large bass excursion can meet the felt before nominal let-off.
    /// Start at that surface rather than injecting a pre-compressed spring.
    pub(crate) fn limit_launch_height(&mut self, surface: f64) {
        self.position = self.position.min(surface - self.bend);
    }

    pub(crate) fn can_strike(&self) -> bool {
        !matches!(
            self.phase,
            Phase::RepetitionDrive | Phase::Flight | Phase::Contact
        ) || self.at_let_off()
    }

    /// Return the modeled travel time for this key release.
    pub(crate) fn release(&mut self, velocity: f64) -> f64 {
        self.return_time = 0.052 - 0.030 * velocity;
        if self.phase == Phase::Checked {
            self.phase = Phase::Return;
            self.elapsed = 0.0;
        }
        self.return_time
    }

    pub(crate) fn strike(&mut self, speed: f64, check_level: f64) {
        // The input speed represents the intended impact on a full stroke.
        // Account for gravity over the free-flight distance, even at pp.
        self.launch_velocity = (speed * speed + 2.0 * GRAVITY * self.let_off).sqrt();
        self.check_level = check_level;
        if matches!(self.phase, Phase::Rest | Phase::Flight) {
            self.bend = 0.0;
            self.bend_velocity = 0.0;
            self.let_go();
            return;
        }

        // A partial release allows the repetition lever to support the
        // roller. Discrete note-on without note-off implies a shallow lift.
        // A jack coming back under a still-falling hammer has less leverage.
        let returning = self.phase == Phase::Rebound;
        let lift = if self.phase == Phase::Return {
            (self.elapsed / (0.35 * self.return_time)).min(1.0)
        } else {
            0.0
        };
        if returning {
            self.launch_velocity *= 0.94;
        }
        self.drive_start = self.position.min(-self.let_off - 0.0008);
        let distance = -self.let_off - self.drive_start;
        // A late repeat has more travel available as the mechanism resets.
        self.drive_time = (2.0 * distance / (0.6 + self.launch_velocity)).clamp(0.0015, 0.012)
            + 0.0015 * (1.0 - lift);
        self.position = self.drive_start;
        self.velocity = 0.0;
        self.elapsed = 0.0;
        self.phase = Phase::RepetitionDrive;
    }

    fn let_go(&mut self) {
        self.position = -self.let_off;
        self.velocity = self.launch_velocity;
        self.elapsed = 0.0;
        self.phase = Phase::Flight;
        // Inertial lag at the end of the driven stroke. It unloads after
        // let-off and is excited again in the opposite direction at impact.
        self.bend -= 0.000045 * self.launch_velocity;
    }

    /// Height to use in the contact solve. None while the jack is engaged
    /// or the hammer is falling clear of the strings.
    pub(crate) fn advance(&mut self, dt: f64, held: bool) -> (Option<f64>, f64) {
        self.elapsed += dt;
        self.bend_velocity -=
            dt * self.shank_omega * (self.shank_omega * self.bend + 0.58 * self.bend_velocity);
        self.bend += dt * self.bend_velocity;
        match self.phase {
            Phase::Flight | Phase::Contact => {
                self.velocity -= GRAVITY * dt;
                self.position += self.velocity * dt;
                (Some(self.position + self.bend), 0.0)
            }
            Phase::RepetitionDrive => {
                let progress = self.elapsed / self.drive_time;
                if progress >= 1.0 {
                    self.let_go();
                } else {
                    self.position =
                        self.drive_start + (-self.let_off - self.drive_start) * progress * progress;
                }
                (None, 0.0)
            }
            Phase::Rebound => {
                self.velocity -= GRAVITY * dt;
                self.position += self.velocity * dt;
                if self.position <= CHECK_POSITION {
                    let impulse = if held {
                        self.check_level * (-self.velocity).min(3.0)
                    } else {
                        0.0
                    };
                    self.position = CHECK_POSITION;
                    self.velocity = 0.0;
                    self.bend = 0.0;
                    self.bend_velocity = 0.0;
                    self.elapsed = 0.0;
                    self.phase = if held { Phase::Checked } else { Phase::Return };
                    return (None, impulse);
                }
                (None, 0.0)
            }
            Phase::Return => {
                let progress = self.elapsed / self.return_time;
                if progress >= 1.0 {
                    self.reset();
                } else if progress < 0.35 {
                    self.position =
                        CHECK_POSITION + (REPETITION_POSITION - CHECK_POSITION) * progress / 0.35;
                } else {
                    self.position = REPETITION_POSITION
                        + (REST_POSITION - REPETITION_POSITION) * (progress - 0.35) / 0.65;
                }
                (None, 0.0)
            }
            Phase::Rest | Phase::Checked => (None, 0.0),
        }
    }

    /// Load the shaft's bending mode with part of the head's acceleration.
    /// As soon as the felt has separated, the action follows the return path.
    /// Return head velocity just before the first impact, including shank flex.
    pub(crate) fn react(
        &mut self,
        dt: f64,
        acceleration: f64,
        force: f64,
        near_strings: bool,
    ) -> Option<f64> {
        let head_speed = self.velocity + self.bend_velocity;
        self.velocity -= dt * acceleration;
        self.bend_velocity -= 0.14 * dt * acceleration;
        let first_contact = self.phase == Phase::Flight && force > 0.0;
        if first_contact {
            self.phase = Phase::Contact;
        }
        if (self.velocity < 0.0 && !near_strings && self.phase == Phase::Contact)
            || self.elapsed > 0.035
        {
            self.phase = Phase::Rebound;
        }
        first_contact.then_some(head_speed)
    }
}

/// Force of a padded mechanical stop, starting after an optional delay.
#[derive(Default)]
pub(crate) struct StopPulse {
    time: f64,
    duration: f64,
    level: f64,
}

impl StopPulse {
    pub(crate) fn start(&mut self, level: f64, duration: f64, delay: f64) {
        self.level = level;
        self.duration = duration;
        self.time = -delay;
    }

    pub(crate) fn active(&self) -> bool {
        self.level != 0.0 && self.time < self.duration
    }

    pub(crate) fn cancel_pending(&mut self) {
        if self.time <= 0.0 {
            self.level = 0.0;
        }
    }

    pub(crate) fn step(&mut self, dt: f64) -> f64 {
        if !self.active() {
            return 0.0;
        }
        let x = (self.time / self.duration).max(0.0);
        self.time += dt;
        self.level * (4.0 * x * (1.0 - x)).powi(2)
    }
}
