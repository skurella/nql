//! Debezium's change events: read as changes of a table's rows, and written.

use nql::maintain::fields_id;
use nql::package::prelude::*;
use nql::package::{Result, RowChange};
use nql::types::element::Kind;
use nql_json::Decoder;
use rdkafka::message::Message;

use crate::connect::decoded;

/// What Debezium puts where an unchanged value was not sent.
const UNAVAILABLE: &str = "__debezium_unavailable_value";

/// What one event does to the table. Events come twice after a restart of the
/// source, and a compacted topic keeps only a row's last, so each says how a
/// row is now, whatever was there.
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
    row: NqlType,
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
            row: row.clone(),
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
            "c" | "r" | "u" => {
                let (after, unchanged) = complete(after.ok_or_else(missing)?, before.as_ref());
                Event::Row(RowChange::Put {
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
                Event::Row(RowChange::Discard(old))
            }
            "t" => Event::Clear,
            "m" => Event::Nothing,
            other => return Err(PackageError::new(format!("{at}: an unknown op '{other}'"))),
        })
    }

    /// The id of a row, as a view that follows the table names it.
    pub fn key_of(&self, row: &Value) -> Id {
        fields_id(&self.key, &self.row, row)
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

/// Whether a value is what stands for one that was not sent: the placeholder
/// as a text, as bytes, as the one element of an array, as a key of a map, or
/// in the error of a type that does not read it.
fn unavailable(value: &Value) -> bool {
    match value {
        Value::Text(text) => &**text == UNAVAILABLE,
        Value::Bytes(bytes) => &**bytes == UNAVAILABLE.as_bytes(),
        Value::List(items) => matches!(items.as_slice(), [one] if unavailable(one)),
        Value::Object(object) => object.iter().any(|(key, _)| key == UNAVAILABLE),
        Value::Error(message) => message.contains(UNAVAILABLE),
        _ => false,
    }
}

/// `after` with what was not sent taken from `before`, and the places of the
/// fields that `before` does not say either: they are as they were.
fn complete(after: Value, before: Option<&Value>) -> (Value, Vec<usize>) {
    let Value::Struct(mut fields) = after else {
        return (after, Vec::new());
    };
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

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use nql::types::value::Object;

    use super::*;

    #[test]
    fn the_placeholder_in_each_form() {
        let text = Value::Text(UNAVAILABLE.into());
        let map = Object::from_pairs([(UNAVAILABLE, text.clone())]);
        for found in [
            text.clone(),
            Value::Bytes(UNAVAILABLE.as_bytes().into()),
            Value::List(vec![text.clone()]),
            Value::Object(Arc::new(map)),
            Value::Error(format!("cannot cast {UNAVAILABLE} to date").into()),
        ] {
            assert!(unavailable(&found), "{found:?}");
        }
        assert!(!unavailable(&Value::List(vec![text.clone(), text])));
        assert!(!unavailable(&Value::Null));
    }
}
