//! A record made into a row.

use nql::package::prelude::*;
use nql::types::time::Timestamp;
use nql_json::Decoder;
use rdkafka::message::{Headers, Message};
use serde::Deserialize;

#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Format {
    Json,
    Text,
    Debezium,
    Changes,
}

/// How the records of a topic are read.
#[derive(Clone)]
pub(crate) struct Decode {
    pub topic: String,
    pub format: Format,
    /// The type of a record's value.
    pub value: NqlType,
    /// With `record`, the type of the key.
    pub record: Option<NqlType>,
}

fn named(name: &str) -> NqlType {
    primitive(&PrimitiveType::new(name))
}

impl Decode {
    pub fn row_type(&self) -> NqlType {
        let Some(key) = &self.record else {
            return self.value.clone();
        };
        let header = vec![
            field("name", named("text")),
            field("value", optional(named("text"))),
        ];
        NqlType::structure(
            vec![
                field("key", optional(key.clone())),
                field("value", optional(self.value.clone())),
                field("partition", named("int")),
                field("offset", named("int")),
                field("time", named("timestamp")),
                field("headers", list(NqlType::structure(header, false))),
            ],
            false,
        )
    }

    /// The row of a record: what does not parse is an error value in its place.
    pub fn row(&self, decoder: &mut Decoder, record: &impl Message) -> Value {
        let at = format!("{}[{}]@{}", self.topic, record.partition(), record.offset());
        let Some(key) = &self.record else {
            return match record.payload() {
                Some(bytes) => self.parse(decoder, bytes, &self.value, &at),
                None if self.value.optional => Value::Null,
                None => Value::Error(format!("{at}: a tombstone").into()),
            };
        };
        let key = match record.key() {
            None => Value::Null,
            Some(bytes) => self.parse_key(decoder, bytes, key, &at),
        };
        let value = match record.payload() {
            None => Value::Null,
            Some(bytes) => self.parse(decoder, bytes, &self.value, &at),
        };
        // Never null, so that it can be the `event_time`: every record has one
        // since Kafka 0.10, and one without is an error where the query reads it.
        let time = match record.timestamp().to_millis() {
            Some(millis) => Value::Timestamp(Timestamp::from_millis(millis)),
            None => Value::Error(format!("{at}: a record without a time").into()),
        };
        let headers = record.headers().into_iter().flat_map(|headers| {
            headers.iter().map(|header| {
                let value = match header.value {
                    None => Value::Null,
                    Some(bytes) => text(bytes, &at),
                };
                Value::Struct(vec![Value::Text(header.key.into()), value])
            })
        });
        Value::Struct(vec![
            key,
            value,
            Value::Int(i64::from(record.partition())),
            Value::Int(record.offset()),
            time,
            Value::List(headers.collect()),
        ])
    }

    fn parse(&self, decoder: &mut Decoder, bytes: &[u8], ty: &NqlType, at: &str) -> Value {
        match self.format {
            Format::Text => text(bytes, at),
            _ => decoder
                .decode(bytes, ty, at)
                .unwrap_or_else(|message| Value::Error(message.into())),
        }
    }

    /// A key of type text is the bytes themselves; any other type is JSON.
    fn parse_key(&self, decoder: &mut Decoder, bytes: &[u8], ty: &NqlType, at: &str) -> Value {
        let is_text = ty.kind.as_primitive().is_some_and(|p| p.name() == "text");
        if is_text {
            return text(bytes, at);
        }
        decoder
            .decode(bytes, ty, at)
            .unwrap_or_else(|message| Value::Error(message.into()))
    }
}

fn text(bytes: &[u8], at: &str) -> Value {
    match std::str::from_utf8(bytes) {
        Ok(text) => Value::Text(text.into()),
        Err(_) => Value::Error(format!("{at}: not UTF-8").into()),
    }
}
