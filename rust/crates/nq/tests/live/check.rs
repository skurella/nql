//! What holds at the end.

use std::collections::BTreeSet;
use std::fs;
use std::thread;
use std::time::{Duration, Instant};

use rdkafka::consumer::{BaseConsumer, Consumer};
use rdkafka::message::Message;
use rdkafka::{ClientConfig, Offset, TopicPartitionList};
use rusqlite::Connection;
use serde_json::Value;

use crate::setup::{Demo, Process};
use crate::writer::Writer;

/// Rows of JSON, the customers and their orders by id.
fn rows(text: &str) -> Vec<Value> {
    let mut rows: Vec<Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).expect("a row"))
        .collect();
    let id = |row: &Value| row["id"].as_i64();
    for row in &mut rows {
        if let Some(orders) = row["orders"].as_array_mut() {
            orders.sort_by_key(id);
        }
    }
    rows.sort_by_key(id);
    rows
}

/// The customers who spent more than `limit`, as `there` keeps them.
fn above(rows: &[Value], limit: i64) -> Vec<(i64, String, i64)> {
    let rows = rows.iter().map(|row| {
        let int = |name: &str| row[name].as_i64().expect("an int");
        let name = row["name"].as_str().expect("a name").to_string();
        (int("id"), name, int("spent"))
    });
    rows.filter(|row| row.2 > limit).collect()
}

fn table(demo: &Demo) -> Vec<(i64, String, i64)> {
    let database = Connection::open(demo.there.join("there.db")).expect("the database");
    let mut statement = database
        .prepare("SELECT id, name, spent FROM big ORDER BY id")
        .expect("the table");
    let rows = statement.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)));
    rows.expect("its rows")
        .map(|row| row.expect("a row"))
        .collect()
}

fn file(demo: &Demo, name: &str) -> Vec<Value> {
    rows(&fs::read_to_string(demo.there.join(name)).unwrap_or_default())
}

/// Waits until everything `there` keeps is what one run of the query over the
/// data as it is gives; gives that.
pub fn settle(demo: &Demo, processes: &[&Process]) -> Vec<Value> {
    let expected = rows(&demo.output(&demo.here, &["live", "-t", "ndjson"]));
    let big = above(&expected, 500);
    let alerts = above(&expected, 1500);
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        let value = file(demo, "whole.ndjson");
        let held = (value == expected, table(demo) == big);
        let alerted = above(&file(demo, "alerts.ndjson"), 1500) == alerts;
        if held == (true, true) && alerted {
            println!(
                "\nOne run of the query over the final data gives {} customers, {} orders, \
                 {} clicks.\n  `there` holds the same value; its table has the {} above 500, \
                 its alerts the {} above 1500.",
                expected.len(),
                sum(&expected, |row| row["orders"]
                    .as_array()
                    .map_or(0, Vec::len)),
                sum(&expected, |row| row["visits"].as_u64().unwrap_or(0)
                    as usize),
                big.len(),
                alerts.len()
            );
            return expected;
        }
        assert!(
            Instant::now() < until,
            "{} running: value, table, alerts same: {held:?} {alerted}\n{value:?}\n{expected:?}",
            processes.len()
        );
        thread::sleep(Duration::from_millis(100));
    }
}

fn sum(rows: &[Value], of: impl Fn(&Value) -> usize) -> usize {
    rows.iter().map(of).sum()
}

/// Every click the writer sent is counted once.
pub fn writer_saw(writer: &Writer, expected: &[Value]) {
    for row in expected {
        let id = row["id"].as_u64().expect("an id");
        let sent = writer.clicked.get(&id).copied().unwrap_or(0);
        assert_eq!(row["visits"].as_u64(), Some(sent), "clicks of {id}");
    }
    println!("  Each click is counted once, the late ones and those sent twice too.");
}

/// No customer is alerted of twice.
pub fn alerts(demo: &Demo, expected: &[Value]) {
    let ids: Vec<i64> = file(demo, "alerts.ndjson")
        .iter()
        .map(|row| row["id"].as_i64().expect("an id"))
        .collect();
    let distinct: BTreeSet<i64> = ids.iter().copied().collect();
    assert_eq!(ids.len(), distinct.len(), "an alert twice: {ids:?}");
    assert_eq!(ids.len(), above(expected, 1500).len());
}

/// The messages of the topic of changes are numbered without gaps.
pub fn topic(demo: &Demo) {
    let consumer: BaseConsumer = ClientConfig::new()
        .set("bootstrap.servers", &demo.broker)
        .set("group.id", "nq-live-test")
        .set("isolation.level", "read_committed")
        .set("enable.partition.eof", "true")
        .create()
        .expect("a consumer");
    let mut list = TopicPartitionList::new();
    list.add_partition_offset(&demo.changes, 0, Offset::Beginning)
        .expect("a partition");
    consumer.assign(&list).expect("assigned");
    let (mut next, mut records, mut headers) = (0, 0, 0);
    let mut renamed: Option<(i64, String)> = None;
    let until = Instant::now() + Duration::from_secs(10);
    while Instant::now() < until {
        let record = match consumer.poll(Duration::from_millis(100)) {
            None => continue,
            Some(Err(rdkafka::error::KafkaError::PartitionEOF(_))) => break,
            Some(record) => record.expect("a record"),
        };
        let line = String::from_utf8_lossy(record.payload().expect("a line")).into_owned();
        let message: Value = serde_json::from_str(&line).expect("JSON");
        records += 1;
        if message.get("nql").is_some() {
            headers += 1;
            continue;
        }
        assert_eq!(message["n"].as_i64(), Some(next), "a gap before {line}");
        if message["more"].as_bool() != Some(true) {
            next += 1;
        }
        // The shortest message that renames a customer, to show one.
        let change = message["change"].to_string();
        let shorter = renamed.as_ref().is_none_or(|(_, c)| change.len() < c.len());
        if change.contains("\"name\":{\"set\"") && shorter {
            renamed = Some((next - 1, change));
        }
    }
    assert_eq!(headers, 1, "headers");
    println!(
        "  The topic `there` read: {records} records, one header, messages 0 to {} \
         without a gap.",
        next - 1
    );
    if let Some((n, change)) = renamed {
        println!("  Message {n}, a rename and what came with it:\n    {change}");
    }
}

/// What `nq status` says of the two, without the tables of state entries.
pub fn status(demo: &Demo) {
    for (name, directory) in [("here", &demo.here), ("there", &demo.there)] {
        println!("\n$ cd {name} && nq status");
        let status = demo.output(directory, &["status"]);
        for line in status.lines().filter(|l| !l.starts_with("      ")) {
            println!("{line}");
        }
    }
}
