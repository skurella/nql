//! A topic as a log: what is in it as changes, then what is appended.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use nql::package::prelude::*;
use nql::package::{Cause, Result, BATCH_ROWS};
use nql::types::time::Timestamp;
use nql::types::value::Object;
use nql_json::Decoder;
use rdkafka::consumer::BaseConsumer;
use rdkafka::message::{Message, OwnedMessage};

use crate::client::Cluster;
use crate::debezium::{Envelopes, Event};
use crate::decode::Decode;
use crate::tail::Tail;
use crate::From;

/// In a position, beside the offsets by partition: the topic's id.
const TOPIC_ID: &str = "topic_id";

/// Why what was read of a topic does not go with the one of its name now.
pub(crate) fn made_again(topic: &str) -> String {
    format!(
        "{topic}: the topic was deleted and made again, so what was read of it is not in it: \
         start again from the beginning"
    )
}

#[derive(Clone)]
pub(crate) struct TopicLog {
    pub cluster: Cluster,
    pub decode: Decode,
    pub from: From,
    /// With `format: debezium`.
    pub events: Option<Envelopes>,
}

impl TopicLog {
    pub fn feed(&self, partitions: usize) -> Feed {
        Feed {
            table: self.decode.topic.clone(),
            names: match &self.events {
                Some(events) => Names::Fields(events.key.clone()),
                None => Names::Given,
            },
            // Rows of several partitions come anywhere: their places are by
            // partition first, so only one partition's are each after the last.
            grows: self.events.is_none() && partitions == 1,
            appends: self.events.is_none(),
            log: Arc::new(self.clone()),
        }
    }

    /// Where each partition is read from, and its end as it is now.
    pub fn offsets(
        &self,
        consumer: &BaseConsumer,
        from: Option<&Value>,
    ) -> Result<Vec<(i32, i64, i64)>> {
        let topic = &self.decode.topic;
        let partitions = self.cluster.partitions(consumer, topic)?;
        let stored = match from {
            None => None,
            Some(Value::Object(object)) => Some(object),
            Some(_) => return Err(self.cluster.failed("not a position of a topic")),
        };
        if let Some(object) = stored {
            if let Some(Value::Text(read)) = object.get(TOPIC_ID) {
                let now = self.cluster.topic_id(consumer, topic)?;
                if now.is_some_and(|now| *now != **read) {
                    return Err(self
                        .cluster
                        .failed(made_again(topic))
                        .because(Cause::Refused));
                }
            }
            let known =
                |name: &str| name == TOPIC_ID || partitions.iter().any(|p| p.to_string() == name);
            if let Some((name, _)) = object.iter().find(|(name, _)| !known(name)) {
                return Err(self
                    .cluster
                    .failed(format!("{topic}: there is no partition {name} any more")));
            }
        }
        let mut offsets = Vec::new();
        for id in partitions {
            let (low, high) = self.cluster.watermarks(consumer, topic, id)?;
            let at = match stored.map(|object| object.get(&id.to_string())) {
                None if self.from == From::Latest => high,
                // A partition that is new since the position.
                None | Some(None) => low,
                Some(Some(Value::Int(at))) if *at < low => {
                    return Err(self.cluster.failed(format!(
                        "{topic}[{id}]: offset {at} has been deleted; the partition starts at {low}"
                    )))
                }
                Some(Some(Value::Int(at))) if *at > high => {
                    return Err(self.cluster.failed(format!(
                        "{topic}[{id}]: offset {at} is past the end, {high}: \
                         the topic is not the one that was read"
                    )))
                }
                Some(Some(Value::Int(at))) => *at,
                Some(Some(_)) => return Err(self.cluster.failed("not a position of a topic")),
            };
            offsets.push((id, at, high));
        }
        Ok(offsets)
    }

    pub fn follow(&self, from: Option<&Value>, run: &Run) -> Result<TopicCommits> {
        let consumer = self.cluster.consumer()?;
        let id = self.cluster.topic_id(&consumer, &self.decode.topic)?;
        let starts: Vec<(i32, i64)> = self
            .offsets(&consumer, from)?
            .into_iter()
            .map(|(id, at, _)| (id, at))
            .collect();
        let tail = Tail::new(
            self.cluster.clone(),
            &self.decode.topic,
            id,
            consumer,
            &starts,
            run.clone(),
        )?;
        Ok(TopicCommits {
            log: self.clone(),
            decoder: Decoder::default(),
            tail,
            told: HashSet::new(),
        })
    }
}

impl Log for TopicLog {
    fn open(&self, tables: &[Wanted], from: Option<&Value>, run: &Run) -> Result<Box<dyn Commits>> {
        if tables.len() != 1 {
            return Err(PackageError::new("a topic is one table"));
        }
        Ok(Box::new(self.follow(from, run)?))
    }

    fn behind(&self, _tables: &[Wanted], from: &Value) -> Result<Option<String>> {
        let consumer = self.cluster.consumer()?;
        let mut records = 0;
        for (_, at, end) in self.offsets(&consumer, Some(from))? {
            records += (end - at).max(0);
        }
        Ok(Some(format!("{records} records")))
    }

    fn shown(&self, from: &Value) -> Value {
        let Value::Object(object) = from else {
            return from.clone();
        };
        let offsets = object.iter().filter(|(name, _)| *name != TOPIC_ID);
        let offsets = offsets.map(|(name, value)| (name.to_string(), value.clone()));
        Value::Object(Arc::new(Object::from_pairs(offsets)))
    }

    fn describe(&self) -> String {
        format!(
            "the topic {} of {}",
            self.decode.topic, self.cluster.brokers
        )
    }
}

pub(crate) struct TopicCommits {
    log: TopicLog,
    decoder: Decoder,
    tail: Tail,
    /// The partitions a commit has said are there.
    told: HashSet<i32>,
}

impl TopicCommits {
    fn position(&self) -> Value {
        let offsets = self
            .tail
            .offsets()
            .map(|(id, at)| (id.to_string(), Value::Int(at)));
        let id = self
            .tail
            .topic_id()
            .map(|id| (TOPIC_ID.to_string(), Value::Text(id.into())));
        Value::Object(Arc::new(Object::from_pairs(offsets.chain(id))))
    }

    /// An append of no rows for each partition not yet heard of, so that one
    /// with no rows holds the watermark back.
    fn announce(&mut self) -> Vec<(usize, TableChange)> {
        if self.log.events.is_some() {
            return Vec::new();
        }
        let told = &mut self.told;
        let new = self.tail.offsets().filter(|(id, _)| told.insert(*id));
        new.map(|(id, _)| {
            let part = i64::from(id);
            let rows = Vec::new();
            (0, TableChange::Append { part, rows })
        })
        .collect()
    }

    fn changes(
        &mut self,
        part: i32,
        records: &[OwnedMessage],
    ) -> Result<Vec<(usize, TableChange)>> {
        let Some(events) = &self.log.events else {
            let rows = records.iter().map(|record| {
                let id = Id::tuple(&[
                    Id::of_value(&Value::Int(i64::from(part))),
                    Id::of_value(&Value::Int(record.offset())),
                ]);
                (id, self.log.decode.row(&mut self.decoder, record))
            });
            let rows = rows.collect();
            let part = i64::from(part);
            return Ok(vec![(0, TableChange::Append { part, rows })]);
        };
        let mut changes = Vec::new();
        let mut rows = Vec::new();
        for record in records {
            match events.event(&mut self.decoder, record)? {
                Event::Row(change) => rows.push(change),
                Event::Clear => {
                    if !rows.is_empty() {
                        changes.push((0, TableChange::Rows(std::mem::take(&mut rows))));
                    }
                    changes.push((0, TableChange::Clear));
                }
                Event::Nothing => {}
            }
        }
        if !rows.is_empty() {
            changes.push((0, TableChange::Rows(rows)));
        }
        Ok(changes)
    }
}

impl Commits for TopicCommits {
    fn next(&mut self, wait: Duration) -> Result<Commit> {
        let taken = self.tail.take(wait, BATCH_ROWS)?;
        let (more, time) = match taken {
            None => (Vec::new(), None),
            Some((part, records)) => {
                let times = records.iter().filter_map(|r| r.timestamp().to_millis());
                let time = times.max().map(Timestamp::from_millis);
                (self.changes(part, &records)?, time)
            }
        };
        // New partitions are said to be there before their rows.
        let mut changes = self.announce();
        changes.extend(more);
        Ok(Commit {
            changes,
            position: Some(self.position()),
            time,
            caught_up: self.tail.caught_up(),
            ended: false,
        })
    }
}
