//! How the change that waits while the result is an error is saved: each save
//! adds what came since the last, so that one does not write it whole. Once
//! what was added is as large as what it was added to, they are written as one.

use std::collections::BTreeMap;

use crate::change::bytes::{self, decode, encode};
use crate::change::{Change, Key};

/// Fewer bytes than this are not written as one.
const COMPACT: usize = 1 << 16;

/// What of the waiting change is saved, and what is still to be.
#[derive(Default)]
pub(super) struct Pending {
    /// Entries are asked for, so what comes is kept for them.
    pub noting: bool,
    /// What was added since the last save.
    added: Option<Change>,
    /// The entries saved are of a change that is gone.
    stale: bool,
    /// How many entries there are, the bytes of the first and of the rest.
    entries: usize,
    first: usize,
    rest: usize,
    /// The entries, while they are loaded.
    loaded: BTreeMap<Key, Change>,
}

impl Pending {
    /// The waiting change is what it was and then `change`.
    pub fn add(&mut self, change: Change) {
        self.added = match self.added.take() {
            Some(added) => added.then(change),
            None => Some(change),
        };
    }

    /// Nothing waits any more.
    pub fn clear(&mut self) {
        self.added = None;
        self.stale = self.entries > 0;
    }

    /// The entries that differ, by their places, for the waiting change `all`.
    pub fn save(&mut self, all: Option<&Change>) -> Vec<(Key, Option<Vec<u8>>)> {
        let mut out = BTreeMap::new();
        if self.stale || all.is_none() {
            out.extend((0..self.entries).map(|at| (Key::index(at), None)));
            (self.entries, self.first, self.rest) = (0, 0, 0);
            self.stale = false;
        }
        let Some(all) = all else {
            return out.into_iter().collect();
        };
        let Some(added) = self.added.take() else {
            return out.into_iter().collect();
        };
        let written = encode(|w| w.change(&added));
        if self.entries == 0 {
            (self.entries, self.first) = (1, written.len());
            out.insert(Key::index(0), Some(written));
        } else if self.rest + written.len() > self.first.max(COMPACT) {
            let whole = encode(|w| w.change(all));
            out.extend((1..self.entries).map(|at| (Key::index(at), None)));
            (self.entries, self.first, self.rest) = (1, whole.len(), 0);
            out.insert(Key::index(0), Some(whole));
        } else {
            self.rest += written.len();
            out.insert(Key::index(self.entries), Some(written));
            self.entries += 1;
        }
        out.into_iter().collect()
    }

    /// Takes in a saved entry; None where it is no change.
    pub fn load(&mut self, key: Key, value: &[u8]) -> Option<()> {
        let change = decode(value, bytes::Reader::change)?;
        match self.entries {
            0 => self.first = value.len(),
            _ => self.rest += value.len(),
        }
        self.entries += 1;
        self.loaded.insert(key, change);
        Some(())
    }

    /// The waiting change the entries that were loaded add up to.
    pub fn loaded(&mut self) -> Option<Change> {
        let pieces = std::mem::take(&mut self.loaded).into_values();
        pieces.fold(None, |all, piece| match all {
            Some(all) => Change::then(all, piece),
            None => Some(piece),
        })
    }
}
