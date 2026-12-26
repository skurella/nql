//! The operations of `Apply` nodes, each on the values its arguments have in
//! one row.

use std::cmp::Ordering;
use std::collections::HashSet;
use std::sync::Arc;

use super::{error_among, first_error};
use crate::plan::ops::{Operation, Order, SortKey, SortKeys};
use crate::stdlib::text::slice_range;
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
        Operation::Index => index(list(row[0]), int(row[1])),
        Operation::First => index(list(row[0]), 0),
        Operation::Slice { from, to } => {
            let mut bounds = row[1..].iter().map(|bound| int(bound));
            let from = from.then(|| bounds.next().expect("a lower bound"));
            let to = to.then(|| bounds.next().expect("an upper bound"));
            let elements = list(row[0]);
            let (from, to) = slice_range(elements.len(), from, to);
            Value::List(elements[from..to].to_vec())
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
        Operation::Direct { .. } => unreachable!("handled above"),
    }
}

fn text(value: &Value) -> &str {
    match value {
        Value::Text(text) => text,
        other => panic!("{other:?} is not a text"),
    }
}

fn int(value: &Value) -> i64 {
    match value {
        Value::Int(n) => *n,
        other => panic!("{other:?} is not an int"),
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

fn compare_keys(a: &Value, b: &Value, by: &SortKeys) -> Ordering {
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

/// The order of two values of one type: null after every present value.
pub fn compare(a: &Value, b: &Value, order: &Order) -> Ordering {
    match (a, b) {
        (Value::Null, Value::Null) => Ordering::Equal,
        (Value::Null, _) => Ordering::Greater,
        (_, Value::Null) => Ordering::Less,
        _ => match order {
            Order::Value => compare_present(a, b),
            Order::Listed(texts) => {
                let place = |value: &Value| texts.iter().position(|t| &**t == text(value));
                place(a).cmp(&place(b))
            }
            Order::Fields(orders) => {
                let (Value::Struct(a), Value::Struct(b)) = (a, b) else {
                    panic!("{a:?} and {b:?} are not structs");
                };
                orders
                    .iter()
                    .zip(a.iter().zip(b))
                    .map(|(order, (a, b))| compare(a, b, order))
                    .find(|ordering| ordering.is_ne())
                    .unwrap_or(Ordering::Equal)
            }
        },
    }
}

fn compare_present(a: &Value, b: &Value) -> Ordering {
    match (a, b) {
        (Value::Bool(a), Value::Bool(b)) => a.cmp(b),
        (Value::Int(a), Value::Int(b)) => a.cmp(b),
        // NaN equals itself and comes after every other float; `-0.0` equals
        // `0.0`.
        (Value::Float(a), Value::Float(b)) => a
            .partial_cmp(b)
            .unwrap_or_else(|| a.is_nan().cmp(&b.is_nan())),
        (Value::Decimal(a), Value::Decimal(b)) => a.cmp(b),
        // UTF-8 bytes order as code points do.
        (Value::Text(a), Value::Text(b)) => a.cmp(b),
        (Value::Bytes(a), Value::Bytes(b)) => a.cmp(b),
        (Value::Date(a), Value::Date(b)) => a.cmp(b),
        (Value::Timestamp(a), Value::Timestamp(b)) => a.cmp(b),
        _ => panic!("cannot order {a:?} and {b:?}"),
    }
}
