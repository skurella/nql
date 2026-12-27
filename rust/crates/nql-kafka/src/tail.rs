//! The records of a topic's partitions as they come, the partition that is
//! furthest behind first, so that none runs far ahead while catching up.
//!
//! It says it has caught up only while the broker answers: a broker that is
//! away is not a topic with nothing new. It also asks which topic it reads, as
//! one of the same name may be made in its place.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use nql::package::{Cause, PackageError, Result, Run};
use rdkafka::consumer::{BaseConsumer, Consumer};
use rdkafka::error::KafkaError;
use rdkafka::message::{Message, OwnedMessage};
use rdkafka::{Offset, TopicPartitionList};

use crate::client::{passing, Cluster};
use crate::feed::made_again;
use crate::identity::{self, Answer};

/// A partition with this many records at hand is not fetched for a while.
const HIGH: usize = 40_000;
const LOW: usize = 20_000;
/// How many records are taken in before the next are handed out.
const ROUND: usize = 10_000;
/// How far in record time one partition may run ahead of another.
const SLACK_MS: i64 = 1_000;
/// A partition that gives nothing this long no longer holds the others back.
const STALL: Duration = Duration::from_secs(5);
/// How often new partitions are looked for.
const REFRESH: Duration = Duration::from_secs(2);
/// How long a wait goes on before the run is asked whether it is cancelled.
const SLICE: Duration = Duration::from_millis(20);
/// How often the broker is asked for the topic, and how long for.
const BEAT: Duration = Duration::from_secs(1);
const ANSWER: Duration = Duration::from_millis(500);

struct Part {
    id: i32,
    /// The offset to go on from: after the last record taken, and after what
    /// follows it that is no record, as the marker of a transaction.
    next: i64,
    /// Nothing more was there when last looked.
    end: bool,
    records: VecDeque<OwnedMessage>,
    /// The time of the last record taken.
    time: i64,
    paused: bool,
    /// Since when it is waited for.
    waited: Option<Instant>,
}

impl Part {
    fn new(id: i32, next: i64) -> Part {
        Part {
            id,
            next,
            end: false,
            records: VecDeque::new(),
            time: i64::MIN,
            paused: false,
            waited: None,
        }
    }
}

pub(crate) struct Tail {
    cluster: Cluster,
    topic: String,
    /// The id of the topic read, where the broker gives ids.
    topic_id: Option<String>,
    consumer: BaseConsumer,
    parts: Vec<Part>,
    refreshed: Instant,
    /// When the broker was last asked for the topic.
    asked: Instant,
    /// The broker has not answered: nothing is known of what is there.
    away: bool,
    /// Records have come since the topic was last found to be the one read.
    unsure: bool,
    run: Run,
}

fn time_of(record: &OwnedMessage) -> i64 {
    record.timestamp().to_millis().unwrap_or(0)
}

impl Tail {
    /// Reads each partition of `starts` from its offset.
    pub fn new(
        cluster: Cluster,
        topic: &str,
        topic_id: Option<String>,
        consumer: BaseConsumer,
        starts: &[(i32, i64)],
        run: Run,
    ) -> Result<Tail> {
        let tail = Tail {
            parts: starts.iter().map(|&(id, at)| Part::new(id, at)).collect(),
            topic: topic.to_string(),
            topic_id,
            refreshed: Instant::now(),
            asked: Instant::now(),
            away: false,
            unsure: false,
            cluster,
            consumer,
            run,
        };
        let list = tail.list(starts)?;
        tail.consumer
            .assign(&list)
            .map_err(|e| tail.cluster.failed(e))?;
        Ok(tail)
    }

    fn list(&self, starts: &[(i32, i64)]) -> Result<TopicPartitionList> {
        let mut list = TopicPartitionList::new();
        for &(id, at) in starts {
            list.add_partition_offset(&self.topic, id, Offset::Offset(at))
                .map_err(|e| self.cluster.failed(e))?;
        }
        Ok(list)
    }

    pub fn topic_id(&self) -> Option<&str> {
        self.topic_id.as_deref()
    }

    /// The next offset of each partition.
    pub fn offsets(&self) -> impl Iterator<Item = (i32, i64)> + '_ {
        self.parts.iter().map(|p| (p.id, p.next))
    }

    /// Whether all that was there has been taken.
    pub fn caught_up(&self) -> bool {
        !self.away && self.parts.iter().all(|p| p.end && p.records.is_empty())
    }

    /// Up to `max` records of one partition; none where none came within `wait`.
    pub fn take(&mut self, wait: Duration, max: usize) -> Result<Option<(i32, Vec<OwnedMessage>)>> {
        let until = Instant::now() + wait;
        let mut pause = Duration::ZERO;
        loop {
            if self.run.is_cancelled() {
                return Err(PackageError::cancelled());
            }
            self.refresh()?;
            self.fetch(pause)?;
            if self.asked.elapsed() >= BEAT {
                self.verify()?;
            }
            if let Some(found) = self.behind() {
                // What has come since the topic was last asked for may be of
                // another of its name.
                if self.unsure && !self.away {
                    self.verify()?;
                }
                if !self.unsure {
                    let records = self.hand_out(found, max)?;
                    self.pass_markers();
                    return Ok(Some(records));
                }
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                self.pass_markers();
                return Ok(None);
            }
            pause = left.min(SLICE);
        }
    }

    /// Asks the broker for the topic: an error where it is another one now.
    fn verify(&mut self) -> Result<()> {
        self.asked = Instant::now();
        match identity::ask(&self.consumer, &self.topic, ANSWER) {
            Answer::Is(id) => {
                if self.topic_id.is_some() && id != self.topic_id {
                    return Err(self
                        .cluster
                        .failed(made_again(&self.topic))
                        .because(Cause::Refused));
                }
                self.unsure = false;
                if self.away {
                    self.look_for_ends();
                }
            }
            Answer::Gone => {
                return Err(self
                    .cluster
                    .failed(format!("{}: the topic was deleted", self.topic)))
            }
            Answer::Nothing => self.lose(),
        }
        Ok(())
    }

    fn lose(&mut self) {
        self.away = true;
        for part in &mut self.parts {
            part.end = false;
        }
    }

    /// Once the broker answers again: whether there is more than was taken, as
    /// the end of a partition is not said twice.
    fn look_for_ends(&mut self) {
        for part in &mut self.parts {
            let found = self.consumer.fetch_watermarks(&self.topic, part.id, ANSWER);
            let Ok((_, high)) = found else {
                return;
            };
            part.end = part.next >= high && part.records.is_empty();
        }
        self.away = false;
    }

    /// Moves a partition whose records have all been taken past what follows
    /// them and is no record: the position is then after it, where retention
    /// may leave the partition's start.
    fn pass_markers(&mut self) {
        let done = |p: &Part| p.end && p.records.is_empty();
        if !self.parts.iter().any(done) {
            return;
        }
        let Ok(positions) = self.consumer.position() else {
            return;
        };
        for part in self.parts.iter_mut().filter(|p| done(p)) {
            let found = positions.find_partition(&self.topic, part.id);
            if let Some(Offset::Offset(at)) = found.map(|p| p.offset()) {
                part.next = part.next.max(at);
            }
        }
    }

    /// Takes in what the consumer has, waiting up to `wait` for the first.
    fn fetch(&mut self, mut wait: Duration) -> Result<()> {
        for _ in 0..ROUND {
            let Some(polled) = self.consumer.poll(wait) else {
                break;
            };
            wait = Duration::ZERO;
            match polled {
                Ok(record) => {
                    let record = record.detach();
                    let id = record.partition();
                    let part = self.parts.iter_mut().find(|p| p.id == id);
                    let part = part.expect("an assigned partition");
                    part.end = false;
                    part.records.push_back(record);
                    self.unsure = true;
                    if part.records.len() >= HIGH && !part.paused {
                        part.paused = true;
                        let list = self.list(&[(id, 0)])?;
                        self.consumer
                            .pause(&list)
                            .map_err(|e| self.cluster.failed(e))?;
                    }
                }
                Err(KafkaError::PartitionEOF(id)) => {
                    if let Some(part) = self.parts.iter_mut().find(|p| p.id == id) {
                        part.end = true;
                    }
                }
                Err(error) if passing(&error) => self.lose(),
                Err(error) => {
                    // Why, where the topic is not the one read.
                    self.verify()?;
                    return Err(self.cluster.failed(format!("{}: {error}", self.topic)));
                }
            }
        }
        Ok(())
    }

    /// The partition whose first record at hand is oldest, unless one that may
    /// hold an older one is still to be heard from.
    fn behind(&mut self) -> Option<usize> {
        let heads = self.parts.iter().enumerate();
        let (found, time) = heads
            .filter_map(|(at, p)| Some((at, time_of(p.records.front()?))))
            .min_by_key(|(_, time)| *time)?;
        let mut held = false;
        for part in &mut self.parts {
            let behind = part.records.is_empty() && !part.end;
            if !behind || part.time.saturating_add(SLACK_MS) >= time {
                part.waited = None;
                continue;
            }
            let since = *part.waited.get_or_insert_with(Instant::now);
            held |= since.elapsed() < STALL;
        }
        (!held).then_some(found)
    }

    /// The records of one partition up to where it runs ahead of the others.
    fn hand_out(&mut self, at: usize, max: usize) -> Result<(i32, Vec<OwnedMessage>)> {
        let others = self.parts.iter().enumerate().filter(|(i, _)| *i != at);
        let limit = others
            .filter_map(|(_, p)| Some(time_of(p.records.front()?)))
            .min()
            .map_or(i64::MAX, |time| time.saturating_add(SLACK_MS));
        let part = &mut self.parts[at];
        let mut records = Vec::new();
        while records.len() < max {
            let Some(head) = part.records.front() else {
                break;
            };
            if time_of(head) > limit && !records.is_empty() {
                break;
            }
            let record = part.records.pop_front().expect("a first record");
            (part.next, part.time) = (record.offset() + 1, time_of(&record));
            records.push(record);
        }
        let (id, resume) = (part.id, part.paused && part.records.len() < LOW);
        if resume {
            part.paused = false;
            let list = self.list(&[(id, 0)])?;
            self.consumer
                .resume(&list)
                .map_err(|e| self.cluster.failed(e))?;
        }
        Ok((id, records))
    }

    /// Takes up partitions the topic has got, from the first record each still
    /// has: retention may have deleted some before the partition was known of.
    fn refresh(&mut self) -> Result<()> {
        if self.away || self.refreshed.elapsed() < REFRESH {
            return Ok(());
        }
        self.refreshed = Instant::now();
        // A broker that is away for a moment is asked again later.
        let found = self
            .cluster
            .partitions_within(&self.consumer, &self.topic, ANSWER);
        let Ok(found) = found else {
            return Ok(());
        };
        // One that cannot say yet where it starts, as one with no leader, is
        // left for the next look.
        let new: Vec<(i32, i64)> = found
            .into_iter()
            .filter(|id| self.parts.iter().all(|p| p.id != *id))
            .filter_map(|id| {
                let found = self.consumer.fetch_watermarks(&self.topic, id, ANSWER);
                Some((id, found.ok()?.0))
            })
            .collect();
        if new.is_empty() {
            return Ok(());
        }
        let list = self.list(&new)?;
        self.consumer
            .incremental_assign(&list)
            .map_err(|e| self.cluster.failed(e))?;
        self.parts
            .extend(new.iter().map(|&(id, at)| Part::new(id, at)));
        Ok(())
    }
}
