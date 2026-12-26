//! The log itself as data: a row for each element each message changed.

use std::sync::Arc;

use nql::change::{diff, Change, Entry, Held, Key};
use nql::package::prelude::*;

use crate::replay::{Replay, Step};

/// `list(struct(n: int, at: dynamic, time: timestamp?, op: text,
/// id: dynamic?, before: T?, after: T?))`, `T` the element of the logged list,
/// or else its value.
pub(crate) fn ty(logged: &NqlType) -> NqlType {
    let (_, item) = Replay::item(logged);
    let of = |name: &str| primitive(&PrimitiveType::new(name));
    let fields = vec![
        field("n", of("int")),
        field("at", of("dynamic")),
        field("time", optional(of("timestamp"))),
        field("op", of("text")),
        field("id", optional(of("dynamic"))),
        field("before", optional(item.clone())),
        field("after", optional(item.clone())),
    ];
    list(NqlType::structure(fields, false))
}

/// An id as a dynamic value: a struct in it as the list of its fields.
fn id_value(id: &Key) -> Value {
    fn dynamic(value: Value) -> Value {
        match value {
            Value::Struct(items) | Value::List(items) => {
                Value::List(items.into_iter().map(dynamic).collect())
            }
            other => other,
        }
    }
    let mut values: Vec<Value> = id.decode().into_iter().map(dynamic).collect();
    match values.len() {
        1 => values.remove(0),
        _ => Value::List(values),
    }
}

/// The rows of one message. `first`: its value is the first of its stream, a
/// snapshot rather than changes.
pub(crate) fn rows(replay: &Replay, logged: &NqlType, step: &Step) -> Vec<(Id, Value)> {
    let (is_list, _) = Replay::item(logged);
    let (Some(change), Some(n), Some(value)) = (&step.change, replay.n, &replay.value) else {
        return Vec::new();
    };
    let number = i64::try_from(n).expect("a message's number");
    let mut out = Vec::new();
    let mut row = |op: &str, id: Value, before: Option<&Held>, after: Option<&Held>| {
        let index = i64::try_from(out.len()).expect("a row's index");
        let restarts = Value::Int(replay.restarts as i64);
        let key = Key::of(&[&restarts, &Value::Int(number), &Value::Int(index)]);
        let of = |held: Option<&Held>| held.map_or(Value::Null, Held::to_value);
        let values = vec![
            Value::Int(number),
            replay.at.clone(),
            replay.time.map_or(Value::Null, Value::Timestamp),
            Value::Text(Arc::from(op)),
            id,
            of(before),
            of(after),
        ];
        out.push((key, Value::Struct(values)));
    };

    let Some(before) = &step.before else {
        match value {
            Held::List(rows) if is_list => {
                for (id, _, value) in rows.iter() {
                    row("snapshot", id_value(&id), None, Some(value));
                }
            }
            _ => row("snapshot", Value::Null, None, Some(value)),
        }
        return out;
    };
    let (Held::List(old), Held::List(new), true) = (before, value, is_list) else {
        if diff(before, value).is_some() {
            row("update", Value::Null, Some(before), Some(value));
        }
        return out;
    };
    // The entries the message has, or else those of what it set.
    let changed = match change {
        Change::List(_) => Some(change.clone()),
        _ => diff(before, value),
    };
    if let Some(Change::List(list)) = changed {
        for (id, entry) in list.entries() {
            let op = match entry {
                Entry::Insert { .. } => "insert",
                Entry::Update { .. } => "update",
                Entry::Remove => "delete",
            };
            row(op, id_value(id), old.get(id), new.get(id));
        }
    }
    out
}
