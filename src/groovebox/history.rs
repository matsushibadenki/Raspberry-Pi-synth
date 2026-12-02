//! In-memory edit history with fixed storage allocated before playback.

use super::{RecordedPattern, RecordedStep};
use std::collections::VecDeque;

const LIMIT: usize = 16;
const MAX_STEPS: usize = 128;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Location {
    pub track: usize,
    pub pattern: usize,
}

#[derive(Clone, Copy)]
pub(super) enum Edit {
    Erase(Location),
    Copy(Location),
    Move { source: Location, target: Location },
}

impl Edit {
    /// Returns the patterns to restore and erase, respectively.
    pub fn changes(self, redo: bool) -> (Option<Location>, Option<Location>) {
        let (restore, erase) = match self {
            Self::Erase(source) => (Some(source), None),
            Self::Copy(target) => (None, Some(target)),
            Self::Move { source, target } => (Some(source), Some(target)),
        };
        if redo {
            (erase, restore)
        } else {
            (restore, erase)
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Entry {
    pub edit: Edit,
    slot: usize,
    len: usize,
}

pub(super) struct History {
    data: Box<[[RecordedStep; MAX_STEPS]]>,
    used: u16,
    undo: VecDeque<Entry>,
    redo: VecDeque<Entry>,
}

impl History {
    pub fn new() -> Self {
        Self {
            data: vec![[RecordedStep::default(); MAX_STEPS]; LIMIT].into_boxed_slice(),
            used: 0,
            undo: VecDeque::with_capacity(LIMIT),
            redo: VecDeque::with_capacity(LIMIT),
        }
    }

    pub fn record(&mut self, edit: Edit, source: &RecordedPattern) {
        let Some(last) = source.iter().rposition(|step| !step.is_empty()) else {
            return;
        };
        while let Some(entry) = self.redo.pop_back() {
            self.discard(entry);
        }
        if self.undo.len() == LIMIT {
            let oldest = self.undo.pop_front().expect("full edit history");
            self.discard(oldest);
        }
        let slot = self.used.trailing_ones() as usize;
        self.used |= 1 << slot;
        let len = last + 1;
        for (dest, step) in self.data[slot][..len].iter_mut().zip(source.iter()) {
            *dest = *step;
        }
        self.undo.push_back(Entry { edit, slot, len });
    }

    pub fn take(&mut self, redo: bool) -> Option<Entry> {
        if redo {
            self.redo.pop_back()
        } else {
            self.undo.pop_back()
        }
    }

    pub fn snapshot(&self, entry: Entry) -> &[RecordedStep] {
        &self.data[entry.slot][..entry.len]
    }

    pub fn finish(&mut self, entry: Entry, redo: bool) {
        if redo {
            self.undo.push_back(entry);
        } else {
            self.redo.push_back(entry);
        }
    }

    pub fn discard(&mut self, entry: Entry) {
        self.used &= !(1 << entry.slot);
    }
}
