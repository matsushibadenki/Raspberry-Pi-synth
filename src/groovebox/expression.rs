//! Step-relative expression curves travel with each recorded note during editing.
use raspberry_pi_synth::midi::MemberExpression;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

const POINTS: usize = 8;
pub(super) const TICKS: u16 = 256;
fn zero(value: &u8) -> bool {
    *value == 0
}

#[derive(Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Point {
    step: u8,
    #[serde(default, skip_serializing_if = "zero")]
    fraction: u8,
    value: MemberExpression,
}

impl Point {
    fn tick(self) -> u16 {
        u16::from(self.step) * TICKS + u16::from(self.fraction)
    }

    // Twice the triangle area between adjacent samples. Small areas are cheap
    // to discard; direction changes and peaks in any of the three controls survive longer.
    fn removal_cost(self, left: Self, right: Self) -> (i64, u16) {
        let span = right.tick() - left.tick();
        let elapsed = i64::from(self.tick() - left.tick());
        let area = |a: i64, b: i64, c: i64| ((b - a) * i64::from(span) - (c - a) * elapsed).abs();
        let pitch = |v: MemberExpression| i64::from(v.bend) * i64::from(v.bend_range);
        let (a, b, c) = (left.value, self.value, right.value);
        let pitch_area = area(pitch(a), pitch(b), pitch(c));
        let timbre_area = area(a.timbre.into(), b.timbre.into(), c.timbre.into());
        let pressure_area = area(a.pressure.into(), b.pressure.into(), c.pressure.into());
        // Scale seven-bit controls to the span of a 14-bit wheel at ±48 semitones.
        (
            pitch_area + (timbre_area + pressure_area) * (128 * 48),
            span,
        )
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Curve {
    points: [Point; POINTS],
    len: u8,
}

impl Curve {
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn point(&self, index: usize) -> Option<(u16, MemberExpression)> {
        self.points[..usize::from(self.len)]
            .get(index)
            .map(|p| (p.tick(), p.value))
    }

    pub fn minimum_duration(&self) -> u16 {
        self.points[..usize::from(self.len)]
            .last()
            .map_or(1, |p| p.tick() + 1)
    }

    pub fn valid_for(&self, gate: u16) -> bool {
        let points = &self.points[..usize::from(self.len)];
        points.first().is_some_and(|p| p.tick() == 0)
            && points.last().is_some_and(|p| p.tick() < gate)
            && points
                .windows(2)
                .all(|pair| pair[0].tick() < pair[1].tick())
            && points.iter().all(|p| p.value.is_valid())
    }

    pub fn push(&mut self, tick: u16, value: MemberExpression) -> bool {
        let len = usize::from(self.len);
        if let Some(last) = self.points[..len].last_mut() {
            if last.value == value || last.tick() > tick {
                return false;
            }
            if last.tick() == tick {
                last.value = value;
                return true;
            }
        }
        let incoming = Point {
            step: (tick / TICKS) as u8,
            fraction: (tick % TICKS) as u8,
            value,
        };
        if len == POINTS {
            let remove = (1..len)
                .min_by_key(|&i| {
                    self.points[i].removal_cost(
                        self.points[i - 1],
                        self.points.get(i + 1).copied().unwrap_or(incoming),
                    )
                })
                .unwrap();
            self.points.copy_within(remove + 1..len, remove);
            self.len -= 1;
        }
        self.points[usize::from(self.len)] = incoming;
        self.len += 1;
        true
    }
}

impl Serialize for Curve {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.points[..usize::from(self.len)].serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Curve {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Points;
        impl<'de> serde::de::Visitor<'de> for Points {
            type Value = Curve;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("up to eight expression points per note")
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> Result<Curve, A::Error> {
                let mut curve = Curve::default();
                while let Some(point) = seq.next_element()? {
                    let slot = curve
                        .points
                        .get_mut(usize::from(curve.len))
                        .ok_or_else(|| serde::de::Error::invalid_length(POINTS + 1, &self))?;
                    *slot = point;
                    curve.len += 1;
                }
                Ok(curve)
            }
        }
        deserializer.deserialize_seq(Points)
    }
}

/// One complete internal step or one actual MIDI Clock pulse interval.
/// Playback waits for a real pulse before entering the following interval.
#[derive(Clone, Copy)]
pub(super) struct Window {
    pub start_frame: u64,
    pub frames: u64,
    pub first: u16,
    pub end: u16,
}

impl Window {
    pub fn fraction(self, frame: u64) -> u16 {
        let elapsed = frame.saturating_sub(self.start_frame).min(self.frames);
        self.first
            + ((elapsed * u64::from(self.end - self.first) / self.frames) as u16)
                .min(self.end - self.first - 1)
    }

    pub fn frame(self, fraction: u16) -> u64 {
        let width = u64::from(self.end - self.first);
        self.start_frame
            + (u64::from(fraction.saturating_sub(self.first)) * self.frames).div_ceil(width)
    }
}
