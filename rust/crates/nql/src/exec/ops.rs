//! The operations of `Apply` nodes, each on the values its arguments have in
//! one row.

use std::cmp::Ordering;
use std::collections::HashSet;
use std::sync::Arc;

use super::{error_among, first_error};
use crate::plan::ops::{Operation, SortKey, SortKeys};
use crate::stdlib::sessions::sessions;
use crate::stdlib::text::slice_range;
use crate::stdlib::time_functions::windows;
use crate::types::order::compare;
use crate::types::value::{Value, ValueKey};

pub fn apply(operation: &Operation, row: &[&Value]) -> Value {
    // A direction changes no value.
    if let Operation::Direct { .. } = operation {
        return row[0].clone();
    }
    // An argument that is an error value, then one that is null, decides.
    if let Some(error) = error_among(row) {
        return error.clone();
    }
    if row.iter().any(|value| matches!(value, Value::Null)) {
        return Value::Null;
    }
    match operation {
        Operation::Split => split(text(row[0]), text(row[1])),
        Operation::Join => join(list(row[0]), text(row[1])),
        Operation::Index => elements(row[0]).map_or(Value::Null, |items| index(items, int(row[1]))),
        Operation::First => index(list(row[0]), 0),
        Operation::Slice { from, to } => {
            let mut bounds = row[1..].iter().map(|bound| int(bound));
            let from = from.then(|| bounds.next().expect("a lower bound"));
            let to = to.then(|| bounds.next().expect("an upper bound"));
            elements(row[0]).map_or(Value::Null, |items| {
                let (from, to) = slice_range(items.len(), from, to);
                Value::List(items[from..to].to_vec())
            })
        }
        Operation::Sort { keys } => sort(list(row[0]), list(row[1]), keys),
        Operation::Distinct => distinct(list(row[0]).iter()),
        Operation::Union { all } => {
            let both = list(row[0]).iter().chain(list(row[1]));
            if *all {
                Value::List(both.cloned().collect())
            } else {
                distinct(both)
            }
        }
        Operation::Windows => windows(row[0], row[1], row[2]),
        Operation::Sessions { gap } => sessions(list(row[0]), list(row[1]), *gap),
        Operation::Direct { .. } => unreachable!("handled above"),
    }
}

fn text(value: &Value) -> &str {
    match value {
        Value::Text(text) => text,
        other => panic!("{other:?} is not a text"),
    }
}

/// An index or a slice bound, of any integer type: one beyond `i64` is past
/// every list's end.
fn int(value: &Value) -> i64 {
    match value {
        Value::Int(n) => *n,
        Value::Decimal(d) => {
            let past = if d.is_negative() { i64::MIN } else { i64::MAX };
            d.to_i128()
                .and_then(|n| i64::try_from(n).ok())
                .unwrap_or(past)
        }
        other => panic!("{other:?} is not an int"),
    }
}

/// What `[i]` and `[a:b]` take part of: a list, which a `dynamic` value may
/// not be.
fn elements(value: &Value) -> Option<&[Value]> {
    match value {
        Value::List(items) => Some(items),
        _ => None,
    }
}

fn list(value: &Value) -> &[Value] {
    match value {
        Value::List(items) => items,
        other => panic!("{other:?} is not a list"),
    }
}

fn split(text: &str, separator: &str) -> Value {
    if separator.is_empty() {
        return Value::Error(Arc::from("split: the separator is empty"));
    }
    Value::List(
        text.split(separator)
            .map(|part| Value::Text(part.into()))
            .collect(),
    )
}

fn join(elements: &[Value], separator: &str) -> Value {
    if let Some(error) = elements.iter().find_map(first_error) {
        return Value::Error(error.clone());
    }
    let parts: Vec<&str> = elements
        .iter()
        .filter(|element| !matches!(element, Value::Null))
        .map(text)
        .collect();
    Value::Text(parts.join(separator).into())
}

fn index(elements: &[Value], index: i64) -> Value {
    let length = elements.len() as i128;
    let index = i128::from(index);
    let position = if index < 0 { index + length } else { index };
    usize::try_from(position)
        .ok()
        .and_then(|position| elements.get(position))
        .cloned()
        .unwrap_or(Value::Null)
}

/// Each value once, the first of its equals.
fn distinct<'v>(elements: impl Iterator<Item = &'v Value>) -> Value {
    let mut seen: HashSet<ValueKey> = HashSet::new();
    let mut kept = Vec::new();
    for element in elements {
        if let Some(error) = first_error(element) {
            return Value::Error(error.clone());
        }
        if seen.insert(ValueKey::exact(element)) {
            kept.push(element.clone());
        }
    }
    Value::List(kept)
}

// --- Sorting -----------------------------------------------------------------

/// The elements in the order of their keys; elements with equal keys keep
/// their order. A key that holds an error value makes the list that error.
fn sort(elements: &[Value], keys: &[Value], by: &SortKeys) -> Value {
    if let Some(error) = keys.iter().find_map(first_error) {
        return Value::Error(error.clone());
    }
    assert_eq!(
        elements.len(),
        keys.len(),
        "sort lists of different lengths"
    );
    let mut positions: Vec<usize> = (0..elements.len()).collect();
    positions.sort_by(|&a, &b| compare_keys(&keys[a], &keys[b], by));
    Value::List(positions.into_iter().map(|i| elements[i].clone()).collect())
}

pub fn compare_keys(a: &Value, b: &Value, by: &SortKeys) -> Ordering {
    match by {
        SortKeys::Element(key) => compare_key(a, b, key),
        SortKeys::Fields(keys) => {
            let (Value::Struct(a), Value::Struct(b)) = (a, b) else {
                // `by: {}` gives no struct fields to compare.
                return Ordering::Equal;
            };
            keys.iter()
                .zip(a.iter().zip(b))
                .map(|(key, (a, b))| compare_key(a, b, key))
                .find(|ordering| ordering.is_ne())
                .unwrap_or(Ordering::Equal)
        }
    }
}

fn compare_key(a: &Value, b: &Value, key: &SortKey) -> Ordering {
    let ordering = compare(a, b, &key.order);
    if key.descending {
        ordering.reverse()
    } else {
        ordering
    }
}
