//! Producing records, with transactions, and reading back what a topic holds.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use nql::package::{Cause, PackageError, Result};
use rdkafka::consumer::{BaseConsumer, Consumer};
use rdkafka::error::{KafkaError, RDKafkaErrorCode};
use rdkafka::message::Message;
use rdkafka::producer::{BaseProducer, BaseRecord, DeliveryResult, Producer, ProducerContext};
use rdkafka::{ClientContext, Offset, TopicPartitionList};

use crate::client::{passing, Cluster, TIMEOUT};

/// How long a transaction may take to end.
const END: Duration = Duration::from_secs(60);
/// How long an open transaction of another writer is waited for.
const SETTLE: Duration = Duration::from_secs(90);

/// The first record the broker did not take.
#[derive(Default, Clone)]
struct Report(Arc<Mutex<Option<KafkaError>>>);

impl ClientContext for Report {}

impl ProducerContext for Report {
    type DeliveryOpaque = ();

    fn delivery(&self, result: &DeliveryResult<'_>, _opaque: ()) {
        if let Err((error, _)) = result {
            let mut first = self.0.lock().expect("the report");
            first.get_or_insert_with(|| error.clone());
        }
    }
}

pub(crate) struct Sender {
    cluster: Cluster,
    producer: BaseProducer<Report>,
    report: Report,
    transactions: bool,
}

impl Sender {
    /// With `transaction`, its records are seen only once committed, and no
    /// other producer of this id can commit after it starts.
    pub fn new(cluster: &Cluster, transaction: Option<&str>) -> Result<Sender> {
        // A transaction that starts as the last one ends is asked for again
        // after the backoff.
        // A whole value is one transaction, so it may take longer than the
        // client's minute.
        let mut options = cluster.options(&[
            ("linger.ms", "5"),
            ("retry.backoff.ms", "5"),
            ("transaction.timeout.ms", "300000"),
        ]);
        // Keys go to the partitions Java clients would put them in.
        options
            .set("partitioner", "murmur2_random")
            .set("enable.idempotence", "true");
        if let Some(id) = transaction {
            options.set("transactional.id", id);
        }
        let report = Report::default();
        let producer: BaseProducer<Report> = options
            .create_with_context(report.clone())
            .map_err(|e| cluster.unmade(e))?;
        let sender = Sender {
            cluster: cluster.clone(),
            producer,
            report,
            transactions: transaction.is_some(),
        };
        if sender.transactions {
            sender
                .producer
                .init_transactions(END)
                .map_err(|e| sender.failed(e))?;
        }
        Ok(sender)
    }

    fn failed(&self, error: KafkaError) -> PackageError {
        // A fatal error is why whatever failed after it did.
        let fatal = self.producer.client().fatal_error().map(|(code, _)| code);
        match fatal.or_else(|| error.rdkafka_error_code()) {
            Some(
                RDKafkaErrorCode::Fenced
                | RDKafkaErrorCode::ProducerFenced
                | RDKafkaErrorCode::InvalidProducerEpoch,
            ) => self
                .cluster
                .failed("another writer has taken the replica over")
                .because(Cause::Refused),
            _ => self.cluster.failed(error),
        }
    }

    pub fn begin(&self) -> Result<()> {
        if !self.transactions {
            return Ok(());
        }
        self.report.0.lock().expect("the report").take();
        self.producer
            .begin_transaction()
            .map_err(|e| self.failed(e))
    }

    /// Serves delivery reports until every record is answered for. The
    /// client's own flush waits a tenth of a second for each round of them.
    fn drain(&self) {
        let started = Instant::now();
        while self.producer.in_flight_count() > 0 && started.elapsed() < END {
            self.producer.poll(Duration::from_millis(1));
        }
    }

    /// Sends what was written since `begin`, all of it or none.
    pub fn commit(&self) -> Result<()> {
        self.drain();
        let done = match self.transactions {
            true => self.producer.commit_transaction(END),
            false => self.producer.flush(END),
        };
        done.map_err(|e| self.failed(e))?;
        self.delivered()
    }

    pub fn abort(&self) {
        if self.transactions {
            // An abort wants the queue served first.
            self.drain();
            // Where this fails, the broker ends the transaction in time.
            let _ = self.producer.abort_transaction(END);
        }
    }

    fn delivered(&self) -> Result<()> {
        match self.report.0.lock().expect("the report").clone() {
            Some(error) => Err(self.failed(error)),
            None => Ok(()),
        }
    }

    /// Queues a record; no value is a tombstone.
    pub fn send(
        &self,
        topic: &str,
        partition: Option<i32>,
        key: Option<&[u8]>,
        value: Option<&[u8]>,
    ) -> Result<()> {
        let mut record: BaseRecord<'_, [u8], [u8]> = BaseRecord::to(topic);
        (record.partition, record.key, record.payload) = (partition, key, value);
        loop {
            match self.producer.send(record) {
                Ok(()) => break,
                Err((KafkaError::MessageProduction(RDKafkaErrorCode::QueueFull), back)) => {
                    record = back;
                    self.producer.poll(Duration::from_millis(10));
                }
                Err((error, _)) => return Err(self.failed(error)),
            }
        }
        self.producer.poll(Duration::ZERO);
        self.delivered()
    }
}

/// The latest value of each key of a topic, as compaction would leave it, of
/// what was committed before now.
pub(crate) fn contents(cluster: &Cluster, topic: &str) -> Result<HashMap<Vec<u8>, Vec<u8>>> {
    let mut found = HashMap::new();
    each(cluster, topic, |key, value| {
        let Some(key) = key else {
            return;
        };
        match value {
            Some(value) => found.insert(key.to_vec(), value.to_vec()),
            None => found.remove(key),
        };
    })?;
    Ok(found)
}

/// The key and value of every record committed to a topic before now.
pub(crate) fn each(
    cluster: &Cluster,
    topic: &str,
    mut with: impl FnMut(Option<&[u8]>, Option<&[u8]>),
) -> Result<()> {
    let consumer = cluster.consumer()?;
    let partitions = cluster.partitions(&consumer, topic)?;
    let mut list = TopicPartitionList::new();
    for &id in &partitions {
        list.add_partition_offset(topic, id, Offset::Beginning)
            .map_err(|e| cluster.failed(e))?;
    }
    settle(cluster, &consumer, topic, &partitions)?;
    consumer.assign(&list).map_err(|e| cluster.failed(e))?;

    let mut ended = std::collections::HashSet::new();
    let mut heard = Instant::now();
    while ended.len() < partitions.len() {
        match consumer.poll(Duration::from_millis(100)) {
            None => {
                if heard.elapsed() >= TIMEOUT {
                    return Err(cluster.failed(format!("{topic}: the broker stopped answering")));
                }
                continue;
            }
            Some(Ok(record)) => {
                ended.remove(&record.partition());
                with(record.key(), record.payload());
            }
            Some(Err(KafkaError::PartitionEOF(id))) => {
                ended.insert(id);
            }
            Some(Err(error)) if passing(&error) => {}
            Some(Err(error)) => return Err(cluster.failed(error)),
        }
        heard = Instant::now();
    }
    Ok(())
}

/// Waits until no open transaction hides records that are in the topic now: a
/// read of committed records ends at the first one that is not.
fn settle(
    cluster: &Cluster,
    committed: &BaseConsumer,
    topic: &str,
    partitions: &[i32],
) -> Result<()> {
    let any = cluster.consumer_at("read_uncommitted", "100")?;
    let started = Instant::now();
    for &id in partitions {
        let (_, end) = cluster.watermarks(&any, topic, id)?;
        while cluster.watermarks(committed, topic, id)?.1 < end {
            if started.elapsed() >= SETTLE {
                return Err(cluster.failed(format!("{topic}: a transaction stays open")));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    Ok(())
}
