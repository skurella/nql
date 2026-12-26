//! Composing two changes made one after the other, without the value.

use std::cmp::Ordering;
use std::iter::Peekable;

use super::apply::apply;
use super::held::Held;
use super::key::Key;
use super::{Change, Entry, ListChange};

impl Change {
    /// The one change that does what this and then `next` do; None where that
    /// is nothing. An element put back as it was stays a change, as its old
    /// value is not known here. Panics where `next` cannot follow this.
    pub fn then(self, next: Change) -> Option<Change> {
        match (self, next) {
            (_, Change::Set(value)) => Some(Change::Set(value)),
            (Change::Set(value), next) => Some(Change::Set(applied(&value, &next))),
            (Change::Struct(first), Change::Struct(second)) => {
                let fields = merged(first, second, |_, a, b| match (a, b) {
                    (Some(a), Some(b)) => a.then(b),
                    (a, b) => a.or(b),
                });
                Change::fields(fields)
            }
            (Change::Object(first), Change::Object(second)) => {
                // A removal is an entry of no change; a key with no entry at
                // all, in either, keeps the other's.
                let entries = merged(first, second, |_, a, b| match (a, b) {
                    (a, None) => a,
                    (_, Some(None)) => Some(None),
                    (Some(Some(a)), Some(Some(b))) => a.then(b).map(Some),
                    (_, Some(b)) => Some(b),
                });
                Change::object(entries)
            }
            (Change::List(first), Change::List(second)) => {
                let entries = merged(
                    first.into_entries(),
                    second.into_entries(),
                    |id, a, b| match (a, b) {
                        (Some(a), Some(b)) => then_entry(id, a, b),
                        (a, b) => a.or(b),
                    },
                );
                ListChange::build(entries)
            }
            (first, second) => panic!("{second:?} cannot follow {first:?}"),
        }
    }
}

fn applied(value: &Held, change: &Change) -> Held {
    apply(value, change).expect("the second change follows the first")
}

/// The entries of two lists sorted by their keys, those of one key made one by
/// `both`, which is given the key and what each side has, and drops a key with
/// None.
fn merged<K: Ord, V>(
    first: Vec<(K, V)>,
    second: Vec<(K, V)>,
    mut both: impl FnMut(&K, Option<V>, Option<V>) -> Option<V>,
) -> Vec<(K, V)> {
    let mut first: Peekable<_> = first.into_iter().peekable();
    let mut second = second.into_iter().peekable();
    let mut out = Vec::new();
    loop {
        let order = match (first.peek(), second.peek()) {
            (Some((a, _)), Some((b, _))) => a.cmp(b),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => return out,
        };
        let a = order.is_le().then(|| first.next()).flatten();
        let b = order.is_ge().then(|| second.next()).flatten();
        let (a_key, a) = a.map_or((None, None), |(key, value)| (Some(key), Some(value)));
        let (b_key, b) = b.map_or((None, None), |(key, value)| (Some(key), Some(value)));
        let key = a_key.or(b_key).expect("one side has an entry");
        if let Some(value) = both(&key, a, b) {
            out.push((key, value));
        }
    }
}

fn then_entry(id: &Key, first: Entry, second: Entry) -> Option<Entry> {
    match (first, second) {
        (Entry::Insert { .. }, Entry::Remove) => None,
        (
            Entry::Insert { place, value },
            Entry::Update {
                place: moved,
                change,
            },
        ) => Some(Entry::Insert {
            // `ListChange::build` drops a place that is the id.
            place: moved.or(place),
            value: match change {
                Some(change) => applied(&value, &change),
                None => value,
            },
        }),
        // The place it was at is not known, so the new one is said, also where
        // it is the id.
        (Entry::Remove, Entry::Insert { place, value }) => Some(Entry::Update {
            place: Some(place.unwrap_or_else(|| id.clone())),
            change: Some(Change::Set(value)),
        }),
        (Entry::Update { .. }, Entry::Remove) => Some(Entry::Remove),
        (
            Entry::Update { place, change },
            Entry::Update {
                place: moved,
                change: next,
            },
        ) => {
            let place: Option<Key> = moved.or(place);
            let change = match (change, next) {
                (Some(a), Some(b)) => a.then(b),
                (a, b) => a.or(b),
            };
            match (place, change) {
                (None, None) => None,
                (place, change) => Some(Entry::Update { place, change }),
            }
        }
        (first, second) => panic!("{second:?} cannot follow {first:?}"),
    }
}
