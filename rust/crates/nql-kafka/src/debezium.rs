//! Debezium's change events: read as changes of a table's rows, and written.

use std::collections::HashSet;

use nql::package::prelude::*;
use nql::package::{Result, RowChange};
use nql::types::element::Kind;
use nql_json::Decoder;
use rdkafka::message::Message;

use crate::connect::decoded;

/// What Debezium puts where an unchanged value was not sent.
const UNAVAILABLE: &str = "__debezium_unavailable_value";

/// What one event does to the table.
pub(crate) enum Event {
    Row(RowChange),
    Clear,
    /// A tombstone, or an event that changes no rows.
    Nothing,
}

/// How events are read: a row's type and the fields that name a row.
#[derive(Clone)]
pub(crate) struct Envelopes {
    pub key: Vec<String>,
    /// The places of the key's fields in a row.
    pub places: Vec<usize>,
    width: usize,
    envelope: NqlType,
    /// The record key: the key's fields, bare or in `payload`.
    record_key: NqlType,
}

/// `fields`, bare or in the `payload` of a message that carries its schema.
fn wrapped(fields: Vec<FieldDef>) -> NqlType {
    let inner = optional(NqlType::structure(fields.clone(), false));
    let mut all = vec![field("payload", inner)];
    all.extend(fields);
    NqlType::structure(all, false)
}

/// The values of a wrapped struct, those of its `payload` where it has one.
fn unwrap(value: Value) -> Vec<Value> {
    let Value::Struct(mut fields) = value else {
        unreachable!("parsed as a struct");
    };
    match fields.remove(0) {
        Value::Struct(payload) => payload,
        _ => fields,
    }
}

impl Envelopes {
    pub fn new(row: &NqlType, key: Vec<String>) -> Result<Envelopes> {
        let Kind::Struct(record) = &row.kind else {
            return Err(PackageError::new(
                "options: 'debezium' needs a 'type' that is a struct",
            ));
        };
        let mut places = Vec::new();
        let mut key_fields = Vec::new();
        for name in &key {
            let place = record.field_index(name).ok_or_else(|| {
                PackageError::new(format!("options: the type has no field '{name}'"))
            })?;
            places.push(place);
            let ty = optional(record.fields[place].ty.clone());
            key_fields.push(field(name, ty));
        }
        let envelope = wrapped(vec![
            field("before", optional(row.clone())),
            field("after", optional(row.clone())),
            field("op", optional(primitive(&PrimitiveType::new("text")))),
        ]);
        Ok(Envelopes {
            width: record.fields.len(),
            record_key: wrapped(key_fields),
            key,
            places,
            envelope,
        })
    }

    pub fn event(&self, decoder: &mut Decoder, record: &impl Message) -> Result<Event> {
        let at = format!(
            "{}[{}]@{}",
            record.topic(),
            record.partition(),
            record.offset()
        );
        let Some(bytes) = record.payload() else {
            return Ok(Event::Nothing);
        };
        let converted = decoded(bytes);
        let bytes = converted.as_deref().unwrap_or(bytes);
        let value = decoder
            .decode(bytes, &self.envelope, &at)
            .map_err(PackageError::new)?;
        if let Value::Error(message) = value {
            return Err(PackageError::new(format!("{at}: {message}")));
        }
        let mut fields = unwrap(value).into_iter();
        let (before, after, op) = (fields.next(), fields.next(), fields.next());
        let row = |value: Option<Value>| value.filter(|v| matches!(v, Value::Struct(_)));
        let (before, after) = (row(before), row(after));
        let Some(Value::Text(op)) = op else {
            return Err(PackageError::new(format!("{at}: not a change event")));
        };
        let missing = || PackageError::new(format!("{at}: a '{op}' event without its row"));
        Ok(match &*op {
            "c" | "r" => Event::Row(RowChange::Insert(after.ok_or_else(missing)?)),
            "u" => {
                let (after, unchanged) = complete(after.ok_or_else(missing)?, before.as_ref());
                Event::Row(RowChange::Update {
                    before,
                    after,
                    unchanged,
                })
            }
            "d" => {
                let old = match before {
                    Some(before) => before,
                    None => self.named(decoder, record, &at)?,
                };
                Event::Row(RowChange::Delete(old))
            }
            "t" => Event::Clear,
            "m" => Event::Nothing,
            other => return Err(PackageError::new(format!("{at}: an unknown op '{other}'"))),
        })
    }

    /// The key of a row.
    pub fn key_of(&self, row: &Value) -> Id {
        let Value::Struct(fields) = row else {
            unreachable!("an event's row is a struct");
        };
        let values: Vec<&Value> = self.places.iter().map(|&at| &fields[at]).collect();
        Id::of(&values)
    }

    /// The change as it is for a table that holds the rows of the keys `seen`.
    /// Events come twice after a restart of the source, and a compacted topic
    /// keeps only a row's last: a row that is there is updated, one that is not
    /// is inserted, and one that is gone is not removed again.
    pub fn fit(&self, change: RowChange, seen: &mut HashSet<Id>) -> Option<RowChange> {
        Some(match change {
            RowChange::Insert(row) => match seen.insert(self.key_of(&row)) {
                true => RowChange::Insert(row),
                false => RowChange::Update {
                    before: None,
                    after: row,
                    unchanged: Vec::new(),
                },
            },
            RowChange::Update {
                before,
                after,
                unchanged,
            } => {
                let old = before.as_ref().map(|row| self.key_of(row));
                let there = old.as_ref().is_some_and(|key| seen.remove(key));
                let there = !seen.insert(self.key_of(&after)) || there;
                match there {
                    true => RowChange::Update {
                        before: before.filter(|_| old.is_some()),
                        after,
                        unchanged,
                    },
                    false => RowChange::Insert(after),
                }
            }
            RowChange::Delete(row) => {
                return seen
                    .remove(&self.key_of(&row))
                    .then_some(RowChange::Delete(row))
            }
        })
    }

    /// A row of nothing but the fields the record's key names.
    fn named(&self, decoder: &mut Decoder, record: &impl Message, at: &str) -> Result<Value> {
        let missing =
            || PackageError::new(format!("{at}: a delete that does not say of which row"));
        let bytes = record.key().ok_or_else(missing)?;
        let converted = decoded(bytes);
        let bytes = converted.as_deref().unwrap_or(bytes);
        let value = decoder
            .decode(bytes, &self.record_key, at)
            .map_err(PackageError::new)?;
        if !matches!(value, Value::Struct(_)) {
            return Err(missing());
        }
        let mut row = vec![Value::Null; self.width];
        for (&place, value) in self.places.iter().zip(unwrap(value)) {
            row[place] = value;
        }
        Ok(Value::Struct(row))
    }
}

/// `after` with what was not sent taken from `before`, and the places of the
/// fields that `before` does not say either: they are as they were.
fn complete(after: Value, before: Option<&Value>) -> (Value, Vec<usize>) {
    let Value::Struct(mut fields) = after else {
        return (after, Vec::new());
    };
    let unavailable = |v: &Value| matches!(v, Value::Text(text) if &**text == UNAVAILABLE);
    let mut unchanged = Vec::new();
    for (place, value) in fields.iter_mut().enumerate() {
        if !unavailable(value) {
            continue;
        }
        *value = match before {
            Some(Value::Struct(old)) if !unavailable(&old[place]) => old[place].clone(),
            _ => {
                unchanged.push(place);
                Value::Null
            }
        };
    }
    (Value::Struct(fields), unchanged)
}

/// The names of the fields of a record key that is a JSON object.
pub(crate) fn key_names(bytes: &[u8]) -> Option<Vec<String>> {
    let dynamic = primitive(&PrimitiveType::new("dynamic"));
    let value = Decoder::default().decode(bytes, &dynamic, "key").ok()?;
    let Value::Object(object) = value else {
        return None;
    };
    let object = match object.get("payload") {
        Some(Value::Object(payload)) if object.get("schema").is_some() => payload,
        _ => &object,
    };
    Some(object.iter().map(|(name, _)| name.to_string()).collect())
}

/// An event, from rows already written as JSON.
pub(crate) fn envelope(
    before: Option<&str>,
    after: Option<&str>,
    op: char,
    source: &str,
    millis: u128,
) -> String {
    let (before, after) = (before.unwrap_or("null"), after.unwrap_or("null"));
    let mut name = String::new();
    nql_json::write_string(&mut name, source);
    format!(
        "{{\"before\":{before},\"after\":{after},\"op\":\"{op}\",\
         \"source\":{{\"name\":{name}}},\"ts_ms\":{millis}}}"
    )
}
