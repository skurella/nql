//! A broker to test against: set `NQL_TEST_KAFKA=localhost:9092`
//! (`tools/streaming/kafka.sh start`); without it the tests pass unrun.

#![allow(dead_code)]

pub mod views;

use std::collections::BTreeMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use nql::package::prelude::*;
use nql::session::Session;
use rdkafka::admin::{AdminClient, AdminOptions, NewPartitions, NewTopic, TopicReplication};
use rdkafka::client::DefaultClientContext;
use rdkafka::producer::{BaseProducer, BaseRecord, Producer};
use rdkafka::{ClientConfig, Offset, TopicPartitionList};

pub fn brokers() -> Option<String> {
    let brokers = std::env::var("NQL_TEST_KAFKA").ok();
    if brokers.is_none() {
        eprintln!("NQL_TEST_KAFKA is not set: not run");
    }
    brokers
}

/// A name no earlier run has used.
pub fn unique(name: &str) -> String {
    let time = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    format!("{name}-{}", time.as_nanos())
}

fn admin(brokers: &str) -> AdminClient<DefaultClientContext> {
    ClientConfig::new()
        .set("bootstrap.servers", brokers)
        .create()
        .unwrap()
}

pub fn create(brokers: &str, name: &str, partitions: i32) -> String {
    let topic = unique(name);
    // The times of `sent` are old: retention by time would delete the records.
    let new = NewTopic::new(&topic, partitions, TopicReplication::Fixed(1));
    let new = new.set("retention.ms", "-1");
    let admin = admin(brokers);
    let made = admin.create_topics([&new], &AdminOptions::new());
    futures_executor::block_on(made).unwrap()[0]
        .as_ref()
        .unwrap();
    topic
}

pub fn add_partitions(brokers: &str, topic: &str, total: usize) {
    let new = NewPartitions::new(topic, total);
    let admin = admin(brokers);
    let made = admin.create_partitions([&new], &AdminOptions::new());
    futures_executor::block_on(made).unwrap()[0]
        .as_ref()
        .unwrap();
}

/// Deletes the records of a partition before `offset`, as retention does.
pub fn delete_records(brokers: &str, topic: &str, partition: i32, offset: i64) {
    let mut list = TopicPartitionList::new();
    list.add_partition_offset(topic, partition, Offset::Offset(offset))
        .unwrap();
    let admin = admin(brokers);
    let done = admin.delete_records(&list, &AdminOptions::new());
    futures_executor::block_on(done).unwrap();
}

pub struct Sent<'a> {
    pub partition: i32,
    pub key: Option<&'a str>,
    pub value: Option<&'a str>,
    pub time: i64,
}

pub fn sent(partition: i32, value: &str) -> Sent<'_> {
    Sent {
        partition,
        key: None,
        value: Some(value),
        time: 1_700_000_000_000,
    }
}

pub fn producer(brokers: &str, transaction: Option<&str>) -> BaseProducer {
    let mut config = ClientConfig::new();
    config.set("bootstrap.servers", brokers);
    if let Some(id) = transaction {
        config.set("transactional.id", id);
    }
    let producer: BaseProducer = config.create().unwrap();
    if transaction.is_some() {
        producer.init_transactions(Duration::from_secs(30)).unwrap();
    }
    producer
}

pub fn send(producer: &BaseProducer, topic: &str, record: &Sent) {
    let mut out: BaseRecord<str, str> = BaseRecord::to(topic)
        .partition(record.partition)
        .timestamp(record.time);
    (out.key, out.payload) = (record.key, record.value);
    loop {
        match producer.send(out) {
            Ok(()) => return,
            Err((_, back)) => {
                out = back;
                producer.poll(Duration::from_millis(10));
            }
        }
    }
}

pub fn produce<'a>(brokers: &str, topic: &str, records: impl IntoIterator<Item = Sent<'a>>) {
    let producer = producer(brokers, None);
    for record in records {
        send(&producer, topic, &record);
        producer.poll(Duration::ZERO);
    }
    producer.flush(Duration::from_secs(30)).unwrap();
}

/// Opens a source of the kafka package, its types written in NQL.
pub fn open(options: Options) -> nql::package::Result<Source> {
    let session = Session::new();
    let parse = |text: &str| {
        session
            .parse_type(text)
            .map_err(|e| PackageError::new(e.message))
    };
    nql_kafka::package().open(options, &Context::new(&parse))
}

pub fn source(brokers: &str, topic: &str, options: Options) -> Source {
    open(options.with("location", format!("kafka://{brokers}/{topic}"))).unwrap()
}

pub const NOW: Duration = Duration::from_millis(100);

pub fn follow(source: &Source, from: Option<&Value>) -> Box<dyn Commits> {
    let feed = source.reader.feed().unwrap();
    let wanted = [Wanted {
        table: feed.table.clone(),
        fields: None,
    }];
    feed.log.open(&wanted, from, &Run::new()).unwrap()
}

/// Appended rows by id until caught up and `count` rows have come, each once;
/// the last position.
pub fn appended(commits: &mut dyn Commits, rows: &mut BTreeMap<Id, Value>, count: usize) -> Value {
    let started = std::time::Instant::now();
    loop {
        let commit = commits.next(NOW).unwrap();
        for (_, change) in commit.changes {
            let TableChange::Append { rows: new, .. } = change else {
                panic!("not an append: {change:?}");
            };
            for (id, row) in new {
                assert!(rows.insert(id, row).is_none(), "a row came twice");
            }
        }
        if commit.caught_up && rows.len() >= count {
            return commit.position.unwrap();
        }
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "{}",
            rows.len()
        );
    }
}

pub fn read(source: &Source) -> Vec<Value> {
    nql::package::testing::read(source).unwrap()
}

pub fn delete_topic(brokers: &str, topic: &str) {
    let admin: rdkafka::admin::AdminClient<rdkafka::client::DefaultClientContext> =
        rdkafka::ClientConfig::new()
            .set("bootstrap.servers", brokers)
            .create()
            .unwrap();
    futures_executor::block_on(admin.delete_topics(&[topic], &rdkafka::admin::AdminOptions::new()))
        .unwrap();
}

pub fn create_named(brokers: &str, topic: &str, partitions: i32) {
    use rdkafka::admin::*;
    let admin: AdminClient<rdkafka::client::DefaultClientContext> = rdkafka::ClientConfig::new()
        .set("bootstrap.servers", brokers)
        .create()
        .unwrap();
    let new = NewTopic::new(topic, partitions, TopicReplication::Fixed(1));
    let new = new.set("retention.ms", "-1");
    for _ in 0..50 {
        let made =
            futures_executor::block_on(admin.create_topics([&new], &AdminOptions::new())).unwrap();
        if made[0].is_ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    panic!("not made");
}
