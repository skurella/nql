//! A topic of a stream of changes as a source: its value, and followed.
//!
//! The topic has one partition, and its records are the lines of the stream. A
//! reader that starts reads them all, so the topic has to keep them all: a
//! writer makes it with no limit of time or size, and a topic whose start is
//! gone is refused. A follower goes on from a record's offset and the number
//! of the message before it, holding the value itself.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use nql::change::{Change, Held};
use nql::package::prelude::*;
use nql::package::Result;
use nql::types::element::Kind;
use nql::types::value::Object;
use nql_changes::Decoder;
use rdkafka::consumer::{BaseConsumer, Consumer};
use rdkafka::error::KafkaError;
use rdkafka::message::Message;
use rdkafka::{Offset, TopicPartitionList};

use crate::client::{passing, Cluster, TIMEOUT};

/// How long a wait goes on before the run is asked whether it is cancelled.
const SLICE: Duration = Duration::from_millis(20);

#[derive(Clone)]
struct Stream {
    cluster: Cluster,
    topic: String,
    /// A decoder that has read the first record, and where the next one is.
    decoder: Decoder,
    after_header: i64,
}

/// What a consumer of the topic gave.
enum Polled {
    /// A line, and the offset after it.
    Line(Vec<u8>, i64),
    /// Nothing more is there.
    End,
    /// Nothing came within the wait.
    Nothing,
}

impl Stream {
    fn name(&self) -> String {
        format!("kafka {}/{}", self.cluster.brokers, self.topic)
    }
}

/// A consumer of the topic from `offset` on.
fn consumer_of(cluster: &Cluster, topic: &str, offset: i64) -> Result<BaseConsumer> {
    let consumer = cluster.consumer_at("read_committed", "10")?;
    let mut list = TopicPartitionList::new();
    list.add_partition_offset(topic, 0, Offset::Offset(offset))
        .map_err(|e| cluster.failed(e))?;
    consumer.assign(&list).map_err(|e| cluster.failed(e))?;
    Ok(consumer)
}

fn poll(cluster: &Cluster, topic: &str, consumer: &BaseConsumer, wait: Duration) -> Result<Polled> {
    match consumer.poll(wait) {
        None => Ok(Polled::Nothing),
        Some(Ok(record)) => {
            let line = record.payload().unwrap_or_default().to_vec();
            Ok(Polled::Line(line, record.offset() + 1))
        }
        Some(Err(KafkaError::PartitionEOF(_))) => Ok(Polled::End),
        Some(Err(error)) if passing(&error) => Ok(Polled::Nothing),
        Some(Err(error)) => Err(cluster.failed(format!("{topic}: {error}"))),
    }
}

/// Refuses a reader that needs records that are gone.
fn holds(cluster: &Cluster, topic: &str, offset: i64) -> Result<()> {
    let consumer = cluster.consumer()?;
    let (low, high) = cluster.watermarks(&consumer, topic, 0)?;
    let fail = |what: String| Err(cluster.failed(format!("{topic}: {what}")));
    if offset < low {
        return fail(format!(
            "offset {offset} has been deleted; a stream of changes is read whole, so its \
             topic has to keep everything"
        ));
    }
    if offset > high {
        return fail(format!(
            "offset {offset} is past the end, {high}: the topic is not the one that was read"
        ));
    }
    Ok(())
}

/// Opens the topic `topic`, whose first record is a header.
pub(crate) fn open(cluster: Cluster, topic: String, context: &Context) -> Result<Source> {
    let fail = |what: &str| cluster.failed(format!("{topic}: {what}"));
    // What a follower may wait for is said so.
    let absent = |what: &str| fail(&format!("{what}: no stream of changes there yet"));
    let consumer = cluster.consumer()?;
    let partitions = match cluster.partitions(&consumer, &topic) {
        Ok(partitions) => partitions,
        Err(error) if error.0.contains("there is no topic") => {
            return Err(absent("there is no such topic"))
        }
        Err(error) => return Err(error),
    };
    if partitions.len() != 1 {
        return Err(cluster.failed(format!("{topic}: a stream of changes has one partition")));
    }

    holds(&cluster, &topic, 0)?;

    let consumer = consumer_of(&cluster, &topic, 0)?;
    let until = Instant::now() + TIMEOUT;
    let (header, after) = loop {
        match poll(&cluster, &topic, &consumer, SLICE)? {
            Polled::Line(line, after) => break (line, after),
            Polled::End => return Err(absent("it holds no header")),
            Polled::Nothing if Instant::now() < until => {}
            Polled::Nothing => return Err(fail("the broker stopped answering")),
        }
    };
    let name = format!("kafka {}/{topic}", cluster.brokers);
    let decoder = Decoder::new(&name, &header, context)?;
    let ty = decoder.ty().clone();
    let stream = Stream {
        cluster,
        topic,
        decoder,
        after_header: after,
    };
    Ok(Source::new(ty, TopicStream(stream)))
}

struct TopicStream(Stream);

impl Reader for TopicStream {
    fn read(&self, _keys: &[Key], _request: &Request, run: &Run) -> Result<Batches> {
        let mut commits = StreamCommits::new(&self.0, None, run)?;
        let value = loop {
            let commit = commits.next(SLICE)?;
            if commits.end && commits.decoder.value().is_none() && commits.first {
                let name = self.0.name();
                return Err(PackageError::new(format!("{name}: holds no value yet")));
            }
            let first = commit.changes.into_iter().next();
            if let Some((_, TableChange::Change(Change::Set(value)))) = first {
                break value;
            }
        };
        Ok(match (&commits.decoder.ty().kind, value) {
            (Kind::List(_), Held::List(rows)) => {
                Batches::of_rows(rows.values().map(Held::to_value).collect())
            }
            (_, value) => Batches::of_value(value.to_value()),
        })
    }

    fn feed(&self) -> Option<Feed> {
        Some(Feed {
            table: self.0.topic.clone(),
            names: Names::Given,
            grows: false,
            appends: false,
            log: Arc::new(StreamLog(self.0.clone())),
        })
    }

    fn describe(&self, _request: &Request) -> String {
        format!("the changes of {}", self.0.name())
    }
}

struct StreamLog(Stream);

/// Where a follower is: the offset to read on from, and the last message.
fn position(offset: i64, n: u64) -> Value {
    let pairs = [
        ("offset", Value::Int(offset)),
        ("n", Value::Int(i64::try_from(n).unwrap_or(i64::MAX))),
    ];
    Value::Object(Arc::new(Object::from_pairs(pairs)))
}

fn at(position: &Value) -> Option<(i64, u64)> {
    let Value::Object(object) = position else {
        return None;
    };
    let (Some(&Value::Int(offset)), Some(&Value::Int(n))) = (object.get("offset"), object.get("n"))
    else {
        return None;
    };
    Some((offset, u64::try_from(n).ok()?))
}

impl Log for StreamLog {
    fn open(&self, tables: &[Wanted], from: Option<&Value>, run: &Run) -> Result<Box<dyn Commits>> {
        if tables.len() != 1 {
            return Err(PackageError::new("a stream of changes is one table"));
        }
        Ok(Box::new(StreamCommits::new(&self.0, from, run)?))
    }

    fn behind(&self, _tables: &[Wanted], from: &Value) -> Result<Option<String>> {
        let Some((offset, _)) = at(from) else {
            return Ok(None);
        };
        let consumer = self.0.cluster.consumer()?;
        let (_, high) = self.0.cluster.watermarks(&consumer, &self.0.topic, 0)?;
        // The marker that ends the last transaction read is still ahead.
        Ok(Some(format!("{} records", (high - offset - 1).max(0))))
    }

    fn describe(&self) -> String {
        format!("the changes of {}", self.0.name())
    }
}

struct StreamCommits {
    stream: Stream,
    consumer: BaseConsumer,
    decoder: Decoder,
    /// The lines taken from the consumer and not yet read.
    lines: VecDeque<(Vec<u8>, i64)>,
    /// Nothing more was there when last looked.
    end: bool,
    /// The whole value is still to be given.
    first: bool,
    /// After the last whole message.
    position: Option<Value>,
    run: Run,
}

impl StreamCommits {
    fn new(stream: &Stream, from: Option<&Value>, run: &Run) -> Result<StreamCommits> {
        let mut decoder = stream.decoder.clone();
        let offset = match from {
            None => stream.after_header,
            Some(from) => {
                let (offset, n) = at(from).ok_or_else(|| {
                    PackageError::new(format!("{}: not a position of it", stream.name()))
                })?;
                holds(&stream.cluster, &stream.topic, offset)?;
                decoder.resume(n);
                offset
            }
        };
        Ok(StreamCommits {
            consumer: consumer_of(&stream.cluster, &stream.topic, offset)?,
            stream: stream.clone(),
            decoder,
            lines: VecDeque::new(),
            end: false,
            first: from.is_none(),
            position: from.cloned(),
            run: run.clone(),
        })
    }

    /// Takes what the consumer has, waiting up to `wait` for something.
    fn fetch(&mut self, mut wait: Duration) -> Result<()> {
        while self.lines.len() < 10_000 {
            match poll(
                &self.stream.cluster,
                &self.stream.topic,
                &self.consumer,
                wait,
            )? {
                Polled::Line(line, after) => {
                    self.lines.push_back((line, after));
                    self.end = false;
                }
                Polled::End => self.end = true,
                Polled::Nothing => break,
            }
            wait = Duration::ZERO;
        }
        Ok(())
    }
}

impl Commits for StreamCommits {
    fn next(&mut self, wait: Duration) -> Result<Commit> {
        let until = Instant::now() + wait;
        loop {
            if self.run.is_cancelled() {
                return Err(PackageError::cancelled());
            }
            let left = until.saturating_duration_since(Instant::now());
            if self.lines.is_empty() {
                self.fetch(left.min(SLICE))?;
            }

            // The lines up to the next whole message.
            while let Some((line, after)) = self.lines.pop_front() {
                let Some(said) = self.decoder.line(&line)? else {
                    continue;
                };
                self.position = Some(position(after, said.n));
                if self.first {
                    continue;
                }
                if self.lines.is_empty() {
                    self.fetch(Duration::ZERO)?;
                }
                let change = said.change.map(|change| (0, TableChange::Change(change)));
                return Ok(Commit {
                    changes: change.into_iter().collect(),
                    position: self.position.clone(),
                    time: said.time,
                    caught_up: self.end && self.lines.is_empty(),
                    ended: false,
                });
            }

            // All there is has been read: the value as it is, the first time.
            if self.first && self.end {
                if let Some(value) = self.decoder.value().cloned() {
                    let n = self.decoder.number().expect("a value came in a message");
                    self.first = false;
                    self.decoder.resume(n);
                    let change = TableChange::Change(Change::Set(value));
                    return Ok(Commit {
                        changes: vec![(0, change)],
                        position: self.position.clone(),
                        time: None,
                        caught_up: true,
                        ended: false,
                    });
                }
            }
            if Instant::now() >= until {
                let following = !self.first;
                return Ok(Commit {
                    changes: Vec::new(),
                    position: self.position.clone().filter(|_| following),
                    time: None,
                    caught_up: following && self.end,
                    ended: false,
                });
            }
        }
    }
}
