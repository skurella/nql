//! A value kept current in a topic, exactly once.
//!
//! Each change and the positions it brings the value up to are one transaction:
//! the records, and the positions in a compacted topic of the replica's own,
//! `nq-positions.NAME`. The name is also the transactional id, so starting a
//! replica stops an older one of the name from committing. Only its own
//! transactions are in that topic: one that another replica left open would
//! hide what is committed after it, for minutes.
//!
//! Rows that only come are records of their own. A value that changes is an
//! upsert topic: one key per row, its latest value, a tombstone once the row is
//! gone. Since a change names only what changed, the rows are held in memory.
//!
//! A replica that starts again is given the whole value (`reset`): it writes
//! the records that differ from what the topic holds, and of rows that only
//! come, those the topic does not hold.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use nql::change::{Change, Entry, Held, Key as Id};
use nql::package::prelude::*;
use nql::package::{Cause, Result};
use nql::types::syntax::type_syntax;
use nql::types::time::Timestamp;
use nql::types::value::Object;
use nql_changes::Encoder;
use nql_json::{to_json, Decoder, Style};
use serde::Deserialize;

use crate::client::Cluster;
use crate::debezium::envelope;
use crate::decode::Format;
use crate::progress::{contents, each, Sender};
use crate::write::{bare_key, rows_of, told_apart, RecordKey};
use crate::{written, Fields, Place};

/// What begins the topic of a replica's positions.
const POSITIONS: &str = "nq-positions.";
/// The longest name a topic can have.
const LONGEST: usize = 249;

/// The topic that holds the positions of the replica `name`: its name, or
/// where that cannot name a topic, what of it can, and a hash of it all.
fn positions_of(name: &str) -> String {
    let legal = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
    let room = LONGEST - POSITIONS.len();
    if name.chars().all(legal) && name.len() <= room {
        return format!("{POSITIONS}{name}");
    }
    // FNV-1a.
    let hash = name.bytes().fold(0xcbf2_9ce4_8422_2325u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    let kept: String = name
        .chars()
        .map(|c| if legal(c) { c } else { '_' })
        .take(room - 17)
        .collect();
    format!("{POSITIONS}{kept}-{hash:016x}")
}

#[derive(Deserialize)]
pub(crate) struct KeepOptions {
    #[serde(flatten)]
    place: Place,
    format: Option<Format>,
    key: Option<Fields>,
    name: Option<String>,
    partitions: Option<i32>,
    #[serde(flatten)]
    unknown: BTreeMap<String, serde_json::Value>,
}

pub(crate) struct TopicReplica {
    pub cluster: Cluster,
    pub topic: String,
    pub format: Format,
    key: Option<Vec<String>>,
    pub name: String,
    partitions: i32,
    open: Option<Open>,
    pub records: u64,
}

pub(crate) struct Open {
    pub sender: Sender,
    /// The id of the topic written, where the broker gives ids.
    topic_id: Option<String>,
    ty: NqlType,
    pub list: bool,
    pub row: NqlType,
    pub key: Option<RecordKey>,
    pub mode: Mode,
    /// The positions last committed.
    at: Value,
}

pub(crate) enum Mode {
    /// Rows only come.
    Append,
    Upsert(Upsert),
    Changes(Encoder),
}

/// The rows as the topic holds them.
#[derive(Default)]
pub(crate) struct Upsert {
    pub value: Option<Held>,
    /// Which row has each record key.
    pub taken: HashMap<Vec<u8>, Id>,
}

pub(crate) fn dynamic() -> NqlType {
    primitive(&PrimitiveType::new("dynamic"))
}

fn object(entries: Vec<(&str, Value)>) -> Value {
    let entries = entries.into_iter().map(|(k, v)| (Arc::<str>::from(k), v));
    Value::Object(Arc::new(Object::from_pairs(entries)))
}

fn now() -> u128 {
    let time = SystemTime::now().duration_since(UNIX_EPOCH);
    time.map_or(0, |t| t.as_millis())
}

impl TopicReplica {
    pub fn new(options: KeepOptions) -> Result<TopicReplica> {
        if let Some(name) = options.unknown.keys().next() {
            return Err(PackageError::new(format!(
                "options: an unknown option '{name}' of a topic kept current"
            )));
        }
        let format = written(options.format)?;
        let (cluster, topic) = options.place.resolve()?;
        Ok(TopicReplica {
            name: options.name.unwrap_or_else(|| format!("nq.{topic}")),
            key: options.key.map(Fields::names),
            partitions: options.partitions.unwrap_or(1),
            cluster,
            topic,
            format,
            open: None,
            records: 0,
        })
    }

    pub(crate) fn open(&mut self) -> &mut Open {
        self.open.as_mut().expect("begin was called")
    }

    /// The record key of a row of a list that changes.
    pub(crate) fn key_of(open: &Open, id: &Id, row: &Value) -> Vec<u8> {
        if let Some(key) = &open.key {
            return key.of(row);
        }
        let mut parts = id.decode();
        let key = match parts.len() {
            1 => parts.remove(0),
            _ => Value::List(parts),
        };
        // A tuple, as a partition and an offset, is written as a list; of one
        // part, as a group's key, as that part.
        match key {
            Value::Struct(mut parts) if parts.len() == 1 => bare_key(&parts.remove(0), &dynamic()),
            Value::Struct(parts) => {
                let parts = told_apart(&Value::List(parts));
                to_json(&dynamic(), &parts, Style::Compact).into_bytes()
            }
            one => bare_key(&one, &dynamic()),
        }
    }

    /// Writes the record of a row, or its removal.
    pub(crate) fn record(
        &mut self,
        key: Option<&[u8]>,
        before: Option<&Value>,
        after: Option<&Value>,
        snapshot: bool,
    ) -> Result<()> {
        let (topic, name, debezium) = (
            self.topic.clone(),
            self.name.clone(),
            self.format == Format::Debezium,
        );
        let open = self.open();
        let json = |row: &Value| to_json(&open.row, row, Style::Compact);
        let (before, after) = (before.map(json), after.map(json));
        let value = match debezium {
            false => after.clone(),
            true => {
                let op = match (&before, &after) {
                    (_, None) => 'd',
                    _ if snapshot => 'r',
                    (None, _) => 'c',
                    _ => 'u',
                };
                let (before, after) = (before.as_deref(), after.as_deref());
                Some(envelope(before, after, op, &name, now()))
            }
        };
        let value = value.as_deref().map(str::as_bytes);
        open.sender.send(&topic, None, key, value)?;
        // A removed row's event is followed by a tombstone, for compaction.
        if debezium && after.is_none() && key.is_some() {
            open.sender.send(&topic, None, key, None)?;
        }
        self.records += 1;
        Ok(())
    }

    /// Writes the positions and ends the transaction begun.
    fn commit(&mut self, at: &Positions) -> Result<()> {
        let (topic, name) = (self.topic.clone(), self.name.clone());
        let open = self.open();
        let mut stored = vec![
            ("topic", Value::Text(topic.into())),
            ("type", Value::Text(type_syntax(&open.ty).into())),
            ("at", at.clone()),
        ];
        if let Some(id) = &open.topic_id {
            stored.push(("topic_id", Value::Text(id.as_str().into())));
        }
        if let Mode::Changes(encoder) = &open.mode {
            stored.push(("next", Value::Int(encoder.next_number() as i64)));
        }
        let stored = to_json(&dynamic(), &object(stored), Style::Compact);
        let (key, value) = (Some(name.as_bytes()), Some(stored.as_bytes()));
        open.sender.send(&positions_of(&name), None, key, value)?;
        open.sender.commit()?;
        open.at = at.clone();
        Ok(())
    }

    /// Runs `write` and commits it with the positions, all or nothing.
    fn transaction(
        &mut self,
        at: &Positions,
        write: impl FnOnce(&mut TopicReplica) -> Result<()>,
    ) -> Result<()> {
        self.open().sender.begin()?;
        let done = write(self).and_then(|()| self.commit(at));
        if done.is_err() {
            self.open().sender.abort();
        }
        done
    }

    /// Writes the lines of a log of changes, one a record, in order.
    fn lines(&mut self, lines: Vec<String>) -> Result<()> {
        let topic = self.topic.clone();
        for line in lines {
            let line = line.trim_end().as_bytes();
            self.open().sender.send(&topic, Some(0), None, Some(line))?;
            self.records += 1;
        }
        Ok(())
    }

    /// Writes a row that has come.
    fn come(&mut self, row: &Value, snapshot: bool) -> Result<()> {
        let key = self.open().key.as_ref().map(|key| key.of(row));
        self.record(key.as_deref(), None, Some(row), snapshot)
    }

    /// Writes the rows a change brings, where rows only come.
    fn append(&mut self, change: &Change) -> Result<()> {
        let refused = || {
            PackageError::new(
                "kafka: rows came before rows already written, as of a topic read that got \
                 another partition, and the query needs where its list ends: start the view again \
                 (--rebuild)",
            )
            .because(Cause::StartOver)
        };
        let Change::List(list) = change else {
            return Err(refused());
        };
        for (_, entry) in list.entries() {
            let Entry::Insert { value, .. } = entry else {
                return Err(refused());
            };
            self.come(&value.to_value(), false)?;
        }
        Ok(())
    }

    /// Writes the rows of the whole value that the topic does not hold yet.
    /// Rows come anywhere, so each is looked for by what it says, as often as
    /// it is there.
    fn catch_up(&mut self, value: &Held) -> Result<()> {
        let Held::List(rows) = value else {
            return Err(PackageError::new("kafka: rows that only come are a list"));
        };
        let debezium = self.format == Format::Debezium;
        let mut written: HashMap<Vec<u8>, usize> = HashMap::new();
        each(&self.cluster, &self.topic, |_, record| {
            let Some(record) = record else {
                return;
            };
            let row = if debezium { after_of(record) } else { record };
            *written.entry(row.to_vec()).or_default() += 1;
        })?;
        for row in rows.values() {
            let row = row.to_value();
            let json = to_json(&self.open().row, &row, Style::Compact);
            match written.get_mut(json.as_bytes()) {
                Some(count) if *count > 0 => *count -= 1,
                _ => self.come(&row, true)?,
            }
        }
        Ok(())
    }
}

/// The `after` of an event this package wrote.
fn after_of(event: &[u8]) -> &[u8] {
    let (start, end) = (b"\"after\":", b",\"op\":\"");
    let from = event.windows(start.len()).position(|w| w == start);
    let from = from.map(|at| at + start.len());
    let to = event.windows(end.len()).rposition(|w| w == end);
    match (from, to) {
        (Some(from), Some(to)) if from <= to => &event[from..to],
        _ => event,
    }
}

impl Replica for TopicReplica {
    /// The topic, whose keys another writer would take over, and the name,
    /// by which another replica would be stopped.
    fn claims(&self) -> Vec<String> {
        let at = &self.cluster.brokers;
        vec![
            format!("the topic {} of {at}", self.topic),
            format!("the replica name '{}' on {at}", self.name),
        ]
    }

    /// An upsert topic writes a change from the rows it holds, which it has
    /// only from the whole value.
    fn holds_positions(&self, shape: &Shape) -> bool {
        let list = rows_of(&shape.ty).0;
        self.format == Format::Changes || (shape.grows && list)
    }

    fn begin(&mut self, shape: &Shape) -> Result<Option<Positions>> {
        let (list, row) = rows_of(&shape.ty);
        let changes = self.format == Format::Changes;
        let append = shape.grows && list && !changes;

        // What makes a record's key: the option, else what names a row where
        // rows change.
        let key = match (&self.key, &shape.key) {
            _ if !list || changes => None,
            (Some(names), _) => Some(RecordKey::new(&row, names)?),
            (None, Some(names)) if !append => Some(match self.format {
                // A Debezium key is an object.
                Format::Debezium => RecordKey::new(&row, names)?,
                _ => RecordKey::named(&row, names)?,
            }),
            (None, _) => None,
        };

        // Stops an older replica of this name before reading what it wrote.
        let sender = Sender::new(&self.cluster, Some(&self.name))?;
        let upsert = !append && !changes;
        let partitions = if changes { 1 } else { self.partitions };
        self.cluster
            .ensure_topic(&self.topic, partitions, upsert, changes)?;
        let positions = positions_of(&self.name);
        self.cluster.ensure_topic(&positions, 1, true, false)?;
        let stored = contents(&self.cluster, &positions)?.remove(self.name.as_bytes());
        let consumer = self.cluster.consumer()?;
        let topic_id = self.cluster.topic_id(&consumer, &self.topic)?;
        let stored = stored.map(|bytes| {
            let stored = Decoder::default().decode(&bytes, &dynamic(), &positions);
            match stored {
                Ok(Value::Object(stored)) => Ok(stored),
                _ => Err(self.cluster.failed("positions that cannot be read")),
            }
        });
        let stored = stored.transpose()?;

        let mut at = None;
        let mut next = None;
        if let Some(stored) = &stored {
            let is = |name: &str, text: &str| matches!(stored.get(name), Some(Value::Text(t)) if &**t == text);
            if !is("topic", &self.topic) || !is("type", &type_syntax(&shape.ty)) {
                return Err(self.cluster.failed(format!(
                    "the replica '{}' has positions of another topic or type; \
                     give another 'name'",
                    self.name
                )));
            }
            // Of a topic that was made again, nothing is there to go on from.
            let was = stored.get("topic_id");
            let made_again = matches!((was, &topic_id), (Some(Value::Text(was)), Some(now))
                if **was != **now);
            if !made_again {
                at = stored.get("at").cloned();
                next = stored.get("next").cloned();
            }
        }

        let mode = if changes {
            let from = match (next, &at) {
                (Some(Value::Int(n)), Some(at)) => Some((n as u64, at.clone())),
                _ => None,
            };
            let header = from.is_none();
            let encoder = Encoder::new(&shape.ty, from);
            if header {
                sender.begin()?;
                let line = encoder.header();
                let line = line.trim_end().as_bytes();
                sender.send(&self.topic, Some(0), None, Some(line))?;
                sender.commit()?;
            }
            Mode::Changes(encoder)
        } else if append {
            Mode::Append
        } else {
            Mode::Upsert(Upsert::default())
        };
        self.open = Some(Open {
            sender,
            topic_id,
            ty: shape.ty.clone(),
            list,
            row,
            key,
            mode,
            at: at.clone().unwrap_or_else(|| object(Vec::new())),
        });
        Ok(at)
    }

    fn at_time(&mut self, time: Option<Timestamp>) {
        if let Mode::Changes(encoder) = &mut self.open().mode {
            encoder.at_time(time);
        }
    }

    fn reset(&mut self, value: &Held, at: &Positions) -> Result<()> {
        self.transaction(at, |replica| match &mut replica.open().mode {
            Mode::Changes(encoder) => {
                let lines = encoder.set(value, at)?;
                replica.lines(lines)
            }
            Mode::Upsert(_) => replica.replace(value),
            Mode::Append => replica.catch_up(value),
        })
    }

    fn apply(&mut self, change: Option<&Change>, at: &Positions) -> Result<()> {
        if change.is_none() && *at == self.open().at {
            return Ok(());
        }
        self.transaction(at, |replica| match &mut replica.open().mode {
            Mode::Changes(encoder) => {
                let lines = encoder.change(change, at).into_iter().collect();
                replica.lines(lines)
            }
            Mode::Upsert(_) => change.map_or(Ok(()), |change| replica.upsert(change)),
            Mode::Append => change.map_or(Ok(()), |change| replica.append(change)),
        })
    }

    fn finish(&mut self) -> Result<Written> {
        self.open = None;
        Ok(Written {
            rows: self.records,
            to: Some(format!("kafka://{}/{}", self.cluster.brokers, self.topic)),
        })
    }
}
