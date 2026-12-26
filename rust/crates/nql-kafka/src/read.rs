//! Opening a topic and reading it once.

use std::collections::{BTreeMap, VecDeque};
use std::time::Duration;

use nql::package::prelude::*;
use nql::package::{Result, RowChange, BATCH_ROWS};
use nql_json::Decoder;
use rdkafka::consumer::{BaseConsumer, Consumer};
use rdkafka::error::KafkaError;
use rdkafka::message::{Message, OwnedMessage};
use rdkafka::{Offset, TopicPartitionList};
use serde::Deserialize;

use crate::client::{passing, Cluster, TIMEOUT};
use crate::debezium::{key_names, Envelopes, Event};
use crate::decode::{Decode, Format};
use crate::feed::TopicLog;
use crate::{Fields, From, Place};

/// How long a wait goes on before the run is asked whether it is cancelled.
const SLICE: Duration = Duration::from_millis(20);

#[derive(Deserialize)]
pub(crate) struct ReadOptions {
    #[serde(flatten)]
    place: Place,
    format: Option<Format>,
    #[serde(rename = "type")]
    ty: Option<String>,
    #[serde(default)]
    from: From,
    #[serde(default)]
    record: bool,
    key_type: Option<String>,
    #[serde(default)]
    follow: bool,
    key: Option<Fields>,
    #[serde(flatten)]
    unknown: BTreeMap<String, serde_json::Value>,
}

pub(crate) fn open(options: ReadOptions, context: &Context) -> Result<Source> {
    let fail = |message: &str| PackageError::new(format!("options: {message}"));
    if let Some(name) = options.unknown.keys().next() {
        return Err(fail(&format!("an unknown option '{name}' of a topic read")));
    }
    let (cluster, topic) = options.place.resolve()?;
    let format = options.format.unwrap_or(Format::Json);
    let ty = |text: &str| (context.parse_type)(text);
    let dynamic = primitive(&PrimitiveType::new("dynamic"));
    let text = primitive(&PrimitiveType::new("text"));
    let value = match (format, &options.ty) {
        (Format::Changes, _) => {
            return Err(fail(
                "'changes' is only written; read the topic as text into changes:-",
            ))
        }
        (Format::Text, None) => text.clone(),
        (Format::Text, Some(written)) => {
            let given = ty(written)?;
            let is_text = given
                .kind
                .as_primitive()
                .is_some_and(|p| p.name() == "text");
            if !is_text {
                return Err(fail("'text' values are of type text or text?"));
            }
            given
        }
        (_, None) => dynamic,
        (_, Some(written)) => ty(written)?,
    };
    if options.key_type.is_some() && !options.record {
        return Err(fail("'key_type' is for 'record: true'"));
    }
    let record = match options.record {
        false => None,
        true => Some(match &options.key_type {
            Some(written) => ty(written)?,
            None => text,
        }),
    };

    // The topic is there, and how many partitions it has.
    let consumer = cluster.consumer()?;
    let partitions = cluster.partitions(&consumer, &topic)?;

    let events = match format {
        Format::Debezium => {
            if options.record || options.from == From::Latest {
                return Err(fail(
                    "'debezium' reads a whole table: no 'record' or 'from'",
                ));
            }
            let key = match options.key {
                Some(key) => key.names(),
                None => first_key(&cluster, &consumer, &topic, &partitions)?,
            };
            Some(Envelopes::new(&value, key)?)
        }
        _ if options.key.is_some() => return Err(fail("reading, 'key' is for 'format: debezium'")),
        _ => None,
    };
    let decode = Decode {
        topic,
        format,
        value,
        record,
    };
    let ty = list(decode.row_type());
    let reader = TopicReader {
        log: TopicLog {
            cluster,
            decode,
            from: options.from,
            events,
        },
        partitions: partitions.len(),
        follow: options.follow,
    };
    Ok(Source::new(ty, reader))
}

/// The fields of the key of a first record, to name a table's rows by.
fn first_key(
    cluster: &Cluster,
    consumer: &BaseConsumer,
    topic: &str,
    partitions: &[i32],
) -> Result<Vec<String>> {
    let missing = || {
        PackageError::new(format!(
            "options: give 'key', the fields that name a row of {topic}"
        ))
    };
    for &partition in partitions {
        let (low, high) = cluster.watermarks(consumer, topic, partition)?;
        if low >= high {
            continue;
        }
        let run = Run::new();
        let mut part = PartRead::new(cluster, consumer, topic, partition, low, high, &run)?;
        let records = part.records(1)?;
        let Some(key) = records.first().and_then(|r| r.key()) else {
            continue;
        };
        return key_names(key).ok_or_else(missing);
    }
    Err(missing())
}

/// The records of one partition between two offsets.
struct PartRead<'a> {
    cluster: &'a Cluster,
    consumer: &'a BaseConsumer,
    end: i64,
    done: bool,
    run: &'a Run,
}

impl<'a> PartRead<'a> {
    fn new(
        cluster: &'a Cluster,
        consumer: &'a BaseConsumer,
        topic: &str,
        partition: i32,
        start: i64,
        end: i64,
        run: &'a Run,
    ) -> Result<PartRead<'a>> {
        assign(cluster, consumer, topic, partition, start)?;
        Ok(PartRead {
            cluster,
            consumer,
            end,
            done: start >= end,
            run,
        })
    }

    /// Up to `max` more records; none once the end is reached.
    fn records(&mut self, max: usize) -> Result<Vec<OwnedMessage>> {
        let mut records = Vec::new();
        while !self.done && records.len() < max {
            if self.run.is_cancelled() {
                return Err(PackageError::cancelled());
            }
            match self.consumer.poll(SLICE) {
                None => {}
                Some(Ok(record)) if record.offset() >= self.end => self.done = true,
                Some(Ok(record)) => {
                    self.done = record.offset() + 1 >= self.end;
                    records.push(record.detach());
                }
                // What is left of the range holds no records.
                Some(Err(KafkaError::PartitionEOF(_))) => self.done = true,
                Some(Err(error)) if passing(&error) => {}
                Some(Err(error)) => return Err(self.cluster.failed(error)),
            }
        }
        Ok(records)
    }
}

fn assign(
    cluster: &Cluster,
    consumer: &BaseConsumer,
    topic: &str,
    partition: i32,
    start: i64,
) -> Result<()> {
    let mut list = TopicPartitionList::new();
    list.add_partition_offset(topic, partition, Offset::Offset(start))
        .map_err(|e| cluster.failed(e))?;
    consumer.assign(&list).map_err(|e| cluster.failed(e))
}

/// The records of every partition in turn, as far as the topic went when the
/// read began.
struct Scan {
    cluster: Cluster,
    topic: String,
    consumer: BaseConsumer,
    /// The partitions still to read: number, first offset, end.
    left: VecDeque<(i32, i64, i64)>,
    reading: Option<(i64, bool)>,
    run: Run,
}

impl Scan {
    fn new(log: &TopicLog, run: &Run) -> Result<Scan> {
        let consumer = log.cluster.consumer_at("read_committed", "10")?;
        // A broker answers for metadata before the first fetch.
        consumer
            .fetch_metadata(Some(&log.decode.topic), TIMEOUT)
            .map_err(|e| log.cluster.failed(e))?;
        let left = log.offsets(&consumer, None)?.into();
        Ok(Scan {
            cluster: log.cluster.clone(),
            topic: log.decode.topic.clone(),
            consumer,
            left,
            reading: None,
            run: run.clone(),
        })
    }

    /// The next records; none at the end.
    fn records(&mut self) -> Result<Vec<OwnedMessage>> {
        loop {
            let (end, done) = match self.reading {
                Some(reading) => reading,
                None => {
                    let Some((partition, start, end)) = self.left.pop_front() else {
                        return Ok(Vec::new());
                    };
                    assign(&self.cluster, &self.consumer, &self.topic, partition, start)?;
                    (end, start >= end)
                }
            };
            let mut part = PartRead {
                cluster: &self.cluster,
                consumer: &self.consumer,
                end,
                done,
                run: &self.run,
            };
            let records = part.records(BATCH_ROWS)?;
            self.reading = (!part.done).then_some((end, false));
            if !records.is_empty() {
                return Ok(records);
            }
        }
    }
}

struct TopicReader {
    log: TopicLog,
    partitions: usize,
    follow: bool,
}

impl Reader for TopicReader {
    fn read(&self, _keys: &[Key], _request: &Request, run: &Run) -> Result<Batches> {
        if let Some(events) = &self.log.events {
            if self.follow {
                return Err(PackageError::new(
                    "a table of change events is not followed by a read",
                ));
            }
            return Ok(Batches::of_rows(table(&self.log, events, run)?));
        }
        let mut decoder = Decoder::default();
        let decode = self.log.decode.clone();
        if self.follow {
            let mut commits = self.log.follow(None, run)?;
            let forever = std::iter::from_fn(move || loop {
                match commits.next(Duration::from_millis(200)) {
                    Err(error) => return Some(Err(error)),
                    Ok(commit) => {
                        let rows: Vec<Value> = commit
                            .changes
                            .into_iter()
                            .flat_map(|(_, change)| match change {
                                TableChange::Append { rows, .. } => rows,
                                _ => Vec::new(),
                            })
                            .map(|(_, row)| row)
                            .collect();
                        if !rows.is_empty() {
                            return Some(Ok(Batch::of_rows(rows)));
                        }
                    }
                }
            });
            return Ok(Batches::new(forever));
        }
        let mut scan = Scan::new(&self.log, run)?;
        let mut failed = false;
        Ok(Batches::new(std::iter::from_fn(move || {
            if failed {
                return None;
            }
            match scan.records() {
                Ok(records) if records.is_empty() => None,
                Ok(records) => {
                    let rows = records.iter().map(|r| decode.row(&mut decoder, r));
                    Some(Ok(Batch::of_rows(rows.collect())))
                }
                Err(error) => {
                    failed = true;
                    Some(Err(error))
                }
            }
        })))
    }

    fn feed(&self) -> Option<Feed> {
        Some(self.log.feed(self.partitions))
    }

    fn describe(&self, _request: &Request) -> String {
        let follow = if self.follow { ", followed" } else { "" };
        format!(
            "kafka {}/{}{follow}",
            self.log.cluster.brokers, self.log.decode.topic
        )
    }
}

/// The table the change events give, its rows in the order of their keys.
fn table(log: &TopicLog, events: &Envelopes, run: &Run) -> Result<Vec<Value>> {
    let key_of = |row: &Value| events.key_of(row);
    let mut rows = BTreeMap::new();
    let mut decoder = Decoder::default();
    let mut scan = Scan::new(log, run)?;
    loop {
        let records = scan.records()?;
        if records.is_empty() {
            return Ok(rows.into_values().collect());
        }
        for record in &records {
            match events.event(&mut decoder, record)? {
                Event::Row(RowChange::Insert(row)) => {
                    rows.insert(key_of(&row), row);
                }
                Event::Row(RowChange::Update {
                    before,
                    mut after,
                    unchanged,
                }) => {
                    let key = before.as_ref().map(key_of);
                    let old = rows.remove(&key.unwrap_or_else(|| key_of(&after)));
                    // What was not sent is as the row had it.
                    if let Value::Struct(fields) = &mut after {
                        for place in unchanged {
                            fields[place] = match &old {
                                Some(Value::Struct(old)) => old[place].clone(),
                                _ => Value::Error("not sent by the source".into()),
                            };
                        }
                    }
                    rows.insert(key_of(&after), after);
                }
                Event::Row(RowChange::Delete(row)) => {
                    rows.remove(&key_of(&row));
                }
                Event::Clear => rows.clear(),
                Event::Nothing => {}
            }
        }
    }
}
