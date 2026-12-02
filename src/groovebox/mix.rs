//! Preloaded song mixer scenes. Slot and track indices follow the song manifest.
use super::{Track, save};
use crate::monitor::MixSceneStatus;
use raspberry_pi_synth::audio::MixSettings;
use serde::{Deserialize, Serialize};

pub(super) const MAX_TRACKS: usize = 8;
const SCENE_SLOTS: usize = 8;
pub(super) type Scene = [TrackMix; MAX_TRACKS];

#[derive(Clone, Copy, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct TrackMix {
    pub muted: bool,
    pub solo: bool,
    pub gain_db: f64,
    pub pan: f64,
}

impl TrackMix {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn settings(self) -> MixSettings {
        MixSettings {
            gain_db: self.gain_db,
            pan: self.pan,
        }
    }

    pub fn effective_muted(self, any_solo: bool) -> bool {
        self.muted || (any_solo && !self.solo)
    }
}

pub(super) struct Scenes {
    slots: [Option<Scene>; SCENE_SLOTS],
    selected: Option<usize>,
    queued: Option<usize>,
    last_recalled: Option<usize>,
    dirty: u8,
    store_held: bool,
    recall_held: bool,
}

impl Scenes {
    pub fn load(stored: &[Option<Vec<TrackMix>>], tracks: usize) -> Result<Self, &'static str> {
        if stored.len() > SCENE_SLOTS {
            return Err("groovebox supports at most eight mix scenes");
        }
        let mut slots = [None; SCENE_SLOTS];
        for (slot, entry) in slots.iter_mut().zip(stored) {
            if let Some(mix) = entry {
                if mix.len() != tracks || !mix.iter().all(|m| m.settings().is_valid()) {
                    return Err("mix scene requires one valid mix per track in manifest order");
                }
                let mut scene = Scene::default();
                scene[..tracks].copy_from_slice(mix);
                *slot = Some(scene);
            }
        }
        Ok(Self {
            slots,
            selected: None,
            queued: None,
            last_recalled: None,
            dirty: 0,
            store_held: false,
            recall_held: false,
        })
    }

    pub fn select(&mut self, index: usize) {
        self.selected = (index < SCENE_SLOTS).then_some(index);
    }

    pub fn reset_controls(&mut self) {
        self.selected = None;
        self.queued = None;
        self.store_held = false;
        self.recall_held = false;
    }

    pub fn capture(&mut self, pressed: bool, tracks: &[Track]) {
        let held = std::mem::replace(&mut self.store_held, pressed);
        if pressed
            && !held
            && let Some(index) = self.selected
        {
            let mut scene = Scene::default();
            for (mix, track) in scene.iter_mut().zip(tracks) {
                *mix = track.mix;
            }
            if self.slots[index] != Some(scene) {
                self.slots[index] = Some(scene);
                self.dirty |= 1 << index;
            }
        }
    }

    pub fn recall(&mut self, pressed: bool) -> Option<Scene> {
        let held = std::mem::replace(&mut self.recall_held, pressed);
        if pressed && !held {
            let scene = self.recall_slot(self.selected?)?;
            self.queued = None;
            Some(scene)
        } else {
            None
        }
    }

    pub fn queue(&mut self, slot: usize) {
        if slot == 127 {
            self.queued = None;
        } else if self.contains(slot) {
            self.queued = Some(slot);
        }
    }

    pub fn contains(&self, slot: usize) -> bool {
        self.slots.get(slot).is_some_and(Option::is_some)
    }

    fn recall_slot(&mut self, slot: usize) -> Option<Scene> {
        let scene = self.slots.get(slot).copied().flatten()?;
        self.last_recalled = Some(slot);
        Some(scene)
    }

    pub fn scene_for_step(&mut self, pattern_start: bool, song_scene: Option<u8>) -> Option<Scene> {
        // A performer's queued recall wins when both cues fall on the same frame.
        let manual = if pattern_start {
            self.queued.take()
        } else {
            None
        };
        let slot = manual.or_else(|| song_scene.map(usize::from))?;
        self.recall_slot(slot)
    }

    pub fn has_pending_changes(&self) -> bool {
        self.dirty != 0
    }

    pub fn flush(&mut self, saver: &mut save::Saver, budget: &mut usize) -> bool {
        while self.dirty != 0 && *budget > 0 {
            let slot = self.dirty.trailing_zeros() as usize;
            let mixes = self.slots[slot].expect("only captured scenes are queued");
            if !saver.send_change(save::Update::Scene { slot, mixes }) {
                return false;
            }
            self.dirty &= !(1 << slot);
            *budget -= 1;
        }
        self.dirty == 0
    }

    pub fn status(
        &self,
        edit_section: Option<usize>,
        assigned_scene: Option<u8>,
    ) -> MixSceneStatus {
        MixSceneStatus {
            edit_section,
            assigned_scene,
            selected: self.selected,
            queued: self.queued,
            last_recalled: self.last_recalled,
            occupied: std::array::from_fn(|slot| self.slots[slot].is_some()),
        }
    }
}
