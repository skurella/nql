//! A query's result written to a topic: each row one record.

use std::collections::BTreeMap;

use nql::package::prelude::*;
use nql::package::Result;
use nql::types::element::Kind;
use nql_json::{to_json, Style};
use serde::Deserialize;

use crate::client::Cluster;
use crate::decode::Format;
use crate::progress::Sender;
use crate::{written, Fields, Place};

#[derive(Deserialize)]
pub(crate) struct WriteOptions {
    #[serde(flatten)]
    place: Place,
    format: Option<Format>,
    key: Option<Fields>,
    partitions: Option<i32>,
    #[serde(flatten)]
    unknown: BTreeMap<String, serde_json::Value>,
}

/// Which fields of a row make its record's key, and their type.
#[derive(Clone)]
pub(crate) struct RecordKey {
    places: Vec<usize>,
    ty: NqlType,
    /// The one field's value is the key, without the object around it.
    bare: bool,
}

/// A record key of one value: a text as it is, anything else as JSON.
pub(crate) fn bare_key(value: &Value, ty: &NqlType) -> Vec<u8> {
    match told_apart(value) {
        Value::Text(text) => text.as_bytes().to_vec(),
        other => to_json(ty, &other, Style::Compact).into_bytes(),
    }
}

impl RecordKey {
    pub fn new(row: &NqlType, names: &[String]) -> Result<RecordKey> {
        let Kind::Struct(record) = &row.kind else {
            return Err(PackageError::new(
                "options: 'key' is of rows that are structs",
            ));
        };
        let mut places = Vec::new();
        let mut fields = Vec::new();
        for name in names {
            let place = record.field_index(name).ok_or_else(|| {
                PackageError::new(format!("options: the rows have no field '{name}'"))
            })?;
            places.push(place);
            fields.push(field(name, record.fields[place].ty.clone()));
        }
        Ok(RecordKey {
            places,
            ty: NqlType::structure(fields, false),
            bare: false,
        })
    }

    /// A key that names rows by itself: of one field, its value alone.
    pub fn named(row: &NqlType, names: &[String]) -> Result<RecordKey> {
        let mut key = RecordKey::new(row, names)?;
        key.bare = key.places.len() == 1;
        Ok(key)
    }

    /// The key of a row: a JSON object of the key's fields, or a bare value.
    pub fn of(&self, row: &Value) -> Vec<u8> {
        let Value::Struct(fields) = row else {
            return to_json(&self.ty, &told_apart(row), Style::Compact).into_bytes();
        };
        if let (true, Kind::Struct(record)) = (self.bare, &self.ty.kind) {
            return bare_key(&fields[self.places[0]], &record.fields[0].ty);
        }
        let key = self.places.iter().map(|&at| told_apart(&fields[at]));
        let key = Value::Struct(key.collect());
        to_json(&self.ty, &key, Style::Compact).into_bytes()
    }
}

/// `value` with each float that JSON has no number for written as its name:
/// in a value each is null, but in a key they are rows of their own.
pub(crate) fn told_apart(value: &Value) -> Value {
    match value {
        Value::Float(x) if !x.is_finite() => Value::Text(x.to_string().into()),
        Value::List(items) => Value::List(items.iter().map(told_apart).collect()),
        Value::Struct(fields) => Value::Struct(fields.iter().map(told_apart).collect()),
        other => other.clone(),
    }
}

/// Whether the value is a list, and the type of a row: of the value itself
/// where it is not.
pub(crate) fn rows_of(ty: &NqlType) -> (bool, NqlType) {
    match &ty.kind {
        Kind::List(list) => (true, (*list.item).clone()),
        _ => (false, ty.clone()),
    }
}

pub(crate) struct TopicWriter {
    cluster: Cluster,
    topic: String,
    key: Option<Vec<String>>,
    partitions: i32,
    open: Option<Open>,
}

struct Open {
    sender: Sender,
    row: NqlType,
    key: Option<RecordKey>,
    rows: u64,
}

impl TopicWriter {
    pub fn new(options: WriteOptions) -> Result<TopicWriter> {
        let fail = |message: String| PackageError::new(format!("options: {message}"));
        if let Some(name) = options.unknown.keys().next() {
            return Err(fail(format!(
                "an unknown option '{name}' of a topic written"
            )));
        }
        if written(options.format)? != Format::Json {
            return Err(fail("a result is written to a topic as json".to_string()));
        }
        let (cluster, topic) = options.place.resolve()?;
        Ok(TopicWriter {
            cluster,
            topic,
            key: options.key.map(Fields::names),
            partitions: options.partitions.unwrap_or(1),
            open: None,
        })
    }

    fn open(&mut self) -> &mut Open {
        self.open.as_mut().expect("begin was called")
    }
}

impl Writer for TopicWriter {
    fn begin(&mut self, ty: &NqlType) -> Result<()> {
        let (_, row) = rows_of(ty);
        let key = self.key.as_ref();
        let key = key.map(|names| RecordKey::new(&row, names)).transpose()?;
        self.cluster
            .ensure_topic(&self.topic, self.partitions, false, false)?;
        let id = format!("nq-write.{}.{}", std::process::id(), unique());
        let sender = Sender::new(&self.cluster, Some(id.as_str()))?;
        sender.begin()?;
        self.open = Some(Open {
            sender,
            row,
            key,
            rows: 0,
        });
        Ok(())
    }

    fn write(&mut self, rows: Vec<Value>) -> Result<()> {
        let topic = self.topic.clone();
        let open = self.open();
        for row in rows {
            let value = to_json(&open.row, &row, Style::Compact);
            let key = open.key.as_ref().map(|key| key.of(&row));
            open.sender
                .send(&topic, None, key.as_deref(), Some(value.as_bytes()))?;
            open.rows += 1;
        }
        Ok(())
    }

    fn finish(&mut self) -> Result<Written> {
        let to = format!("kafka://{}/{}", self.cluster.brokers, self.topic);
        let open = self.open();
        open.sender.commit()?;
        let rows = open.rows;
        self.open = None;
        Ok(Written { rows, to: Some(to) })
    }

    fn abort(&mut self) {
        if let Some(open) = self.open.take() {
            open.sender.abort();
        }
    }
}

/// A number no other writer of this process has had.
fn unique() -> u128 {
    let time = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    time.map_or(0, |t| t.as_nanos())
}
