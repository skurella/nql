//! The change between two values.

use std::collections::BTreeMap;
use std::sync::Arc;

use super::held::{by_key, identical, Held};
use super::key::Key;
use super::rows::Rows;
use super::{Change, Entry, ListChange};
use crate::types::value::{Object, Value};

/// The change that makes `old` into `new`; None where they are equal. It goes
/// into structs by field, lists by id and dynamic objects by key; anything
/// else that differs is set. What the two share is not looked into.
pub fn diff(old: &Held, new: &Held) -> Option<Change> {
    match (old, new) {
        (Held::Struct(a), Held::Struct(b)) if a.len() == b.len() => {
            if Arc::ptr_eq(a, b) {
                return None;
            }
            let fields = a.iter().zip(b.iter()).zip(0..);
            Change::fields(
                fields
                    .filter_map(|((a, b), index)| Some((index, diff(a, b)?)))
                    .collect(),
            )
        }
        (Held::List(a), Held::List(b)) => diff_rows(a, b),
        (Held::Value(Value::Object(a)), Held::Value(Value::Object(b))) => diff_objects(a, b),
        (Held::Value(a), Held::Value(b)) => (!identical(a, b)).then(|| Change::Set(new.clone())),
        _ => Some(Change::Set(new.clone())),
    }
}

fn diff_objects(old: &Arc<Object>, new: &Arc<Object>) -> Option<Change> {
    if Arc::ptr_eq(old, new) {
        return None;
    }
    let held = |value: &Value| Held::Value(value.clone());
    let olds = by_key(old);
    let news = by_key(new);
    let removed = old
        .iter()
        .filter(|(key, _)| !news.contains_key(key))
        .map(|(key, _)| (Arc::from(key), None));
    let changed = new.iter().filter_map(|(key, value)| {
        let change = match olds.get(key) {
            Some(before) => diff(&held(before), &held(value))?,
            None => Change::Set(held(value)),
        };
        Some((Arc::from(key), Some(change)))
    });
    Change::object(removed.chain(changed).collect())
}

fn diff_rows(old: &Rows, new: &Rows) -> Option<Change> {
    if old.ptr_eq(new) {
        return None;
    }
    if let (Some(a), Some(b)) = (old.indexed(), new.indexed()) {
        return diff_indexed(a, b);
    }
    if let Some(differences) = old.keyed_differences(new) {
        return diff_elements(differences.old, differences.new);
    }
    diff_elements(old.iter().collect(), new.iter().collect())
}

/// Lists whose ids are indexes, compared index by index.
fn diff_indexed(old: &[Held], new: &[Held]) -> Option<Change> {
    let mut entries = Vec::new();
    for (index, (a, b)) in old.iter().zip(new).enumerate() {
        if let Some(change) = diff(a, b) {
            let entry = Entry::Update {
                place: None,
                change: Some(change),
            };
            entries.push((Key::index(index), entry));
        }
    }
    for index in new.len()..old.len() {
        entries.push((Key::index(index), Entry::Remove));
    }
    for (index, value) in new.iter().enumerate().skip(old.len()) {
        let entry = Entry::Insert {
            place: None,
            value: value.clone(),
        };
        entries.push((Key::index(index), entry));
    }
    ListChange::build(entries)
}

/// The change between the elements `old` and `new`, as (id, place, value),
/// paired by id.
fn diff_elements(old: Vec<(Key, Key, &Held)>, new: Vec<(Key, Key, &Held)>) -> Option<Change> {
    type Side<'a> = Option<(Key, &'a Held)>;
    let mut pairs: BTreeMap<Key, (Side, Side)> = BTreeMap::new();
    for (id, place, value) in old {
        pairs.entry(id).or_default().0 = Some((place, value));
    }
    for (id, place, value) in new {
        pairs.entry(id).or_default().1 = Some((place, value));
    }
    let entries = pairs.into_iter().filter_map(|(id, pair)| {
        let entry = match pair {
            (Some((from, a)), Some((to, b))) => Entry::Update {
                place: (from != to).then_some(to),
                change: diff(a, b),
            },
            (Some(_), None) => Entry::Remove,
            (None, Some((place, value))) => Entry::Insert {
                place: Some(place),
                value: value.clone(),
            },
            (None, None) => return None,
        };
        Some((id, entry))
    });
    ListChange::build(entries.collect())
}
