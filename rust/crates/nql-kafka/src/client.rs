//! Clients of one cluster.

use std::time::Duration;

use nql::package::{Cause, PackageError, Result};
use rdkafka::admin::{AdminClient, AdminOptions, NewTopic, TopicReplication};
use rdkafka::client::DefaultClientContext;
use rdkafka::consumer::{BaseConsumer, Consumer};
use rdkafka::error::{KafkaError, RDKafkaErrorCode};
use rdkafka::ClientConfig;

use crate::identity::{self, Answer};

/// How long a broker is waited for.
pub(crate) const TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone)]
pub(crate) struct Cluster {
    pub brokers: String,
    config: Vec<(String, String)>,
}

impl Cluster {
    pub fn new(brokers: String, config: Vec<(String, String)>) -> Cluster {
        Cluster { brokers, config }
    }

    /// The options of a client: the given ones over `defaults`.
    pub fn options(&self, defaults: &[(&str, &str)]) -> ClientConfig {
        let mut options = ClientConfig::new();
        options.set("bootstrap.servers", &self.brokers);
        for (name, value) in defaults {
            options.set(*name, *value);
        }
        for (name, value) in &self.config {
            options.set(name, value);
        }
        options
    }

    pub fn failed(&self, error: impl std::fmt::Display) -> PackageError {
        PackageError::new(format!("kafka {}: {error}", self.brokers))
    }

    /// Why a client could not be made, without the value of the option it
    /// names, which may be a password.
    pub fn unmade(&self, error: KafkaError) -> PackageError {
        let KafkaError::ClientConfig(_, why, name, value) = error else {
            return self.failed(error);
        };
        let why = match value.is_empty() {
            true => why,
            false => why.replace(&value, "…"),
        };
        self.failed(format!("config '{name}': {why}"))
    }

    /// A consumer that joins no group and reads what transactions committed.
    pub fn consumer(&self) -> Result<BaseConsumer> {
        self.consumer_at("read_committed", "100")
    }

    /// `wait` is how many milliseconds the broker holds a fetch that finds
    /// nothing: a change of what is assigned waits for it to end.
    pub fn consumer_at(&self, isolation: &str, wait: &str) -> Result<BaseConsumer> {
        let mut options = self.options(&[
            ("group.id", "nq"),
            ("fetch.wait.max.ms", wait),
            ("fetch.queue.backoff.ms", "10"),
        ]);
        options
            .set("enable.auto.commit", "false")
            .set("enable.auto.offset.store", "false")
            .set("isolation.level", isolation)
            .set("enable.partition.eof", "true")
            .set("auto.offset.reset", "error")
            .set("allow.auto.create.topics", "false");
        options.create().map_err(|e| self.unmade(e))
    }

    /// A failure to ask the brokers: they may answer later.
    fn unanswered(&self, error: &KafkaError, said: impl std::fmt::Display) -> PackageError {
        match passing(error) {
            true => self.failed(said).because(Cause::Away),
            false => self.failed(said),
        }
    }

    /// The numbers of the topic's partitions, in order.
    pub fn partitions(&self, consumer: &BaseConsumer, topic: &str) -> Result<Vec<i32>> {
        self.partitions_within(consumer, topic, TIMEOUT)
    }

    pub fn partitions_within(
        &self,
        consumer: &BaseConsumer,
        topic: &str,
        wait: Duration,
    ) -> Result<Vec<i32>> {
        let metadata = consumer
            .fetch_metadata(Some(topic), wait)
            .map_err(|e| self.unanswered(&e, &e))?;
        let found = metadata.topics().iter().find(|t| t.name() == topic);
        let mut partitions: Vec<i32> = found
            .map(|t| t.partitions().iter().map(|p| p.id()).collect())
            .unwrap_or_default();
        if partitions.is_empty() {
            return Err(self.failed(format!("there is no topic '{topic}'")));
        }
        partitions.sort_unstable();
        Ok(partitions)
    }

    /// The first offset of a partition and the one after its last.
    pub fn watermarks(
        &self,
        consumer: &BaseConsumer,
        topic: &str,
        partition: i32,
    ) -> Result<(i64, i64)> {
        consumer
            .fetch_watermarks(topic, partition, TIMEOUT)
            .map_err(|e| self.unanswered(&e, format!("{topic}[{partition}]: {e}")))
    }

    /// The id of a topic that is there, where the broker gives ids.
    pub fn topic_id(&self, consumer: &BaseConsumer, topic: &str) -> Result<Option<String>> {
        match identity::ask(consumer, topic, TIMEOUT) {
            Answer::Is(id) => Ok(id),
            Answer::Gone => Err(self.failed(format!("there is no topic '{topic}'"))),
            Answer::Nothing => Err(self.failed(format!("{topic}: the broker does not answer"))),
        }
    }

    /// Makes the topic where it is not there; with `forever`, one that keeps
    /// every record.
    pub fn ensure_topic(
        &self,
        topic: &str,
        partitions: i32,
        compact: bool,
        forever: bool,
    ) -> Result<()> {
        let admin: AdminClient<DefaultClientContext> =
            self.options(&[]).create().map_err(|e| self.unmade(e))?;
        let mut new = NewTopic::new(topic, partitions, TopicReplication::Fixed(-1));
        if compact {
            new = new.set("cleanup.policy", "compact");
        }
        if forever {
            new = new.set("retention.ms", "-1").set("retention.bytes", "-1");
        }
        let options = AdminOptions::new().operation_timeout(Some(TIMEOUT));
        let made = futures_executor::block_on(admin.create_topics([&new], &options))
            .map_err(|e| self.failed(e))?;
        match made.into_iter().next() {
            Some(Err((_, code))) if code != RDKafkaErrorCode::TopicAlreadyExists => {
                Err(self.failed(format!("making the topic '{topic}': {code}")))
            }
            _ => Ok(()),
        }
    }
}

/// Whether an error from a poll goes away by itself.
pub(crate) fn passing(error: &KafkaError) -> bool {
    matches!(
        error.rdkafka_error_code(),
        Some(
            RDKafkaErrorCode::BrokerTransportFailure
                | RDKafkaErrorCode::AllBrokersDown
                | RDKafkaErrorCode::OperationTimedOut
                | RDKafkaErrorCode::RequestTimedOut
                | RDKafkaErrorCode::NotLeaderForPartition
                | RDKafkaErrorCode::LeaderNotAvailable
                | RDKafkaErrorCode::Resolve
        )
    )
}
