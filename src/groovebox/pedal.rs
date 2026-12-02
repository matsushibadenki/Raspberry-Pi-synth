//! A step can contain one final pedal value at each of its 256 timing ticks.
use serde::{Deserialize, Deserializer, Serialize, Serializer, ser::SerializeSeq};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct PedalLane {
    events: [u128; 2],
    down: [u128; 2],
}

impl PedalLane {
    pub fn is_empty(&self) -> bool {
        self.events == [0, 0]
    }

    pub fn set(&mut self, fraction: u8, down: bool) -> bool {
        let i = usize::from(fraction / 128);
        let bit = 1u128 << (fraction % 128);
        let changed = self.events[i] & bit == 0 || (self.down[i] & bit != 0) != down;
        self.events[i] |= bit;
        if down {
            self.down[i] |= bit;
        } else {
            self.down[i] &= !bit;
        }
        changed
    }

    pub fn first(&self) -> Option<u8> {
        let i = self.events.iter().position(|bits| *bits != 0)?;
        Some((i * 128 + self.events[i].trailing_zeros() as usize) as u8)
    }

    pub fn last_value(&self) -> Option<bool> {
        let i = self.events.iter().rposition(|bits| *bits != 0)?;
        let bit = 1u128 << (127 - self.events[i].leading_zeros());
        Some(self.down[i] & bit != 0)
    }

    pub fn pop_at(&mut self, fraction: u8) -> Option<bool> {
        let i = usize::from(fraction / 128);
        let bit = 1u128 << (fraction % 128);
        if self.events[i] & bit == 0 {
            return None;
        }
        self.events[i] &= !bit;
        Some(self.down[i] & bit != 0)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Event {
    fraction: u8,
    down: bool,
}

impl Serialize for PedalLane {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(None)?;
        let mut lane = *self;
        while let Some(fraction) = lane.first() {
            seq.serialize_element(&Event {
                fraction,
                down: lane.pop_at(fraction).unwrap(),
            })?;
        }
        seq.end()
    }
}

impl<'de> Deserialize<'de> for PedalLane {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Events;
        impl<'de> serde::de::Visitor<'de> for Events {
            type Value = PedalLane;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("pedal changes in ascending tick order")
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> Result<PedalLane, A::Error> {
                let mut lane = PedalLane::default();
                let mut previous = None;
                while let Some(Event { fraction, down }) = seq.next_element()? {
                    if previous.is_some_and(|last| last >= fraction) {
                        return Err(serde::de::Error::custom(
                            "pedal events must have distinct ascending fractions",
                        ));
                    }
                    lane.set(fraction, down);
                    previous = Some(fraction);
                }
                Ok(lane)
            }
        }
        deserializer.deserialize_seq(Events)
    }
}
