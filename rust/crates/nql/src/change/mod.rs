//! A change to a value: a tree with the value's own shape, which says which
//! fields, which ids and which keys changed, down to what they changed to.
//!
//! Every list here knows its elements' ids ([`Held`]). No change is `None`,
//! never an empty node: [`Change::fields`], [`Change::object`] and
//! [`ListChange::build`] drop empty parts.
//!
//! The laws, with `v` a value and `a`, `b` changes made one after the other:
//! `apply(apply(v, a), b) == apply(v, a.then(b))`, `then` is associative,
//! `apply(apply(v, a), a.inverse(v)) == v` and `apply(v, diff(v, w)) == w`.
//! Two values are equal here whatever the order of the keys of their dynamic
//! objects, which no change records.

mod apply;
pub mod bytes;
mod compose;
mod decode;
mod diff;
mod held;
mod key;
#[cfg(any(test, feature = "testing"))]
pub mod random;
mod rows;
#[cfg(test)]
mod tests;

use std::sync::Arc;

pub use apply::{apply, Mismatch, Step};
pub use diff::diff;
pub use held::Held;
pub use key::Key;
pub use rows::Rows;

/// What happened to a value.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    /// Replaced: a primitive, a null, a whole.
    Set(Held),
    /// The fields that changed, by their place in the struct, in order.
    Struct(Vec<(u32, Change)>),
    /// The keys of a dynamic object that changed, in key order; None: removed.
    /// Removing a key that is not there does nothing, since a key added and
    /// then removed composes to a removal.
    Object(Vec<(Arc<str>, Option<Change>)>),
    /// The elements of a list that changed.
    List(ListChange),
}

/// The entries of a change of a list: by id, in id order, each id once.
#[derive(Clone, Debug, PartialEq)]
pub struct ListChange {
    entries: Vec<(Key, Entry)>,
}

/// What happened to one element of a list.
#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    /// A new element. No place: its place is its id.
    Insert {
        place: Option<Key>,
        value: Held,
    },
    /// An element moved, changed or both. No place: it stays where it is. A
    /// place is where it is now, also where that is its id.
    Update {
        place: Option<Key>,
        change: Option<Change>,
    },
    Remove,
}

impl Change {
    /// The change of a struct's fields; None where there are none.
    pub fn fields(mut fields: Vec<(u32, Change)>) -> Option<Change> {
        fields.sort_by_key(|(index, _)| *index);
        let repeated = fields.windows(2).any(|pair| pair[0].0 == pair[1].0);
        assert!(!repeated, "a field changed twice in one change");
        (!fields.is_empty()).then_some(Change::Struct(fields))
    }

    /// The change of a dynamic object's keys; None where there are none.
    pub fn object(mut entries: Vec<(Arc<str>, Option<Change>)>) -> Option<Change> {
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        let repeated = entries.windows(2).any(|pair| pair[0].0 == pair[1].0);
        assert!(!repeated, "a key changed twice in one change");
        (!entries.is_empty()).then_some(Change::Object(entries))
    }

    /// How many leaves it has: the leaves of the values it brings, and one for
    /// each removal and each move without a change.
    pub fn size(&self) -> usize {
        match self {
            Change::Set(value) => value.leaves(),
            Change::Struct(fields) => fields.iter().map(|(_, change)| change.size()).sum(),
            Change::Object(entries) => entries
                .iter()
                .map(|(_, change)| change.as_ref().map_or(1, Change::size))
                .sum(),
            Change::List(list) => list
                .entries
                .iter()
                .map(|(_, entry)| match entry {
                    Entry::Insert { value, .. } => value.leaves(),
                    Entry::Update { change, .. } => change.as_ref().map_or(1, Change::size),
                    Entry::Remove => 1,
                })
                .sum(),
        }
    }
}

impl ListChange {
    /// The change of a list's elements, given by id in any order; None where
    /// there is none. An update of nothing is dropped, and an insert at its
    /// id's own place says no place. Panics where an id is there twice.
    pub fn build(mut entries: Vec<(Key, Entry)>) -> Option<Change> {
        entries.retain(|(_, entry)| {
            !matches!(
                entry,
                Entry::Update {
                    place: None,
                    change: None
                }
            )
        });
        for (id, entry) in &mut entries {
            if let Entry::Insert { place, .. } = entry {
                if place.as_ref() == Some(id) {
                    *place = None;
                }
            }
        }
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        let repeated = entries.windows(2).any(|pair| pair[0].0 == pair[1].0);
        assert!(!repeated, "an id changed twice in one change");
        (!entries.is_empty()).then_some(Change::List(ListChange { entries }))
    }

    /// The entries, in id order.
    pub fn entries(&self) -> &[(Key, Entry)] {
        &self.entries
    }

    pub fn into_entries(self) -> Vec<(Key, Entry)> {
        self.entries
    }
}
