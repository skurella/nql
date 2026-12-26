mod common;

use common::*;
use nql::change::{Change, Entry};
use nql::package::prelude::*;
use nql::package::Run;
use nql::session::Session;

/// Rows out of order within their partitions, over three of them: what is
/// late is so in one run as when followed, and a filter's rows come as they
/// are read.
#[test]
fn event_time_over_partitions() {
    let Some(brokers) = brokers() else { return };
    let topic = create(&brokers, "events", 3);
    // Partition 2 has no rows at first.
    let second = |n: i64| {
        let jitter = [0, 7, -20, 3, -2, -45, 1][n as usize % 7];
        (n + jitter).clamp(0, 3599)
    };
    let values: Vec<String> = (0..300)
        .map(|n| {
            let at = second(n);
            format!(
                "{{\"n\":{n},\"ts\":\"2026-01-01T00:{:02}:{:02}Z\"}}",
                at / 60,
                at % 60
            )
        })
        .collect();
    let records = values.iter().enumerate();
    produce(
        &brokers,
        &topic,
        records.map(|(n, value)| sent((n % 2) as i32, value)),
    );

    let session = || {
        let mut session = Session::new().with(nql_kafka::package());
        let options = Options::at(&format!("kafka://{brokers}/{topic}"))
            .with("type", "struct(n: int, ts: timestamp)")
            .with("event_time", "ts")
            .with("lateness", "10s");
        session.open("events", "kafka", options).unwrap();
        session
    };
    let query = "events.n";
    let numbers = |value: Value| {
        let Value::List(rows) = value else {
            panic!("a list");
        };
        let mut numbers: Vec<i64> = rows
            .iter()
            .map(|row| match row {
                Value::Int(n) => *n,
                other => panic!("{other:?}"),
            })
            .collect();
        numbers.sort_unstable();
        numbers
    };
    let once = numbers(session().prepare(query).unwrap().run().unwrap());
    assert!(once.len() < 300 && once.len() > 150, "{}", once.len());

    let session = session();
    let prepared = session.prepare(query).unwrap();
    let mut following = prepared.follow(Run::new()).unwrap();
    let caught_up = |following: &mut nql::session::Following| loop {
        if following.next(NOW).unwrap().caught_up && following.value().is_some() {
            return;
        }
    };
    caught_up(&mut following);
    assert_eq!(numbers(following.value().unwrap().to_value()), once);
    // A partition with no rows yet holds the watermark back.
    assert_eq!(following.next(NOW).unwrap().watermark, None);
    let late = "{\"n\":900,\"ts\":\"2026-01-01T00:00:00Z\"}";
    produce(&brokers, &topic, [sent(2, late)]);
    loop {
        let moved = following.next(NOW).unwrap();
        // A filtered or projected row comes once and stays.
        if let Some(change) = moved.change {
            let Change::List(list) = change else {
                panic!("{change:?}");
            };
            let inserts = list.entries().iter();
            assert!(inserts
                .clone()
                .all(|(_, e)| matches!(e, Entry::Insert { .. })));
        }
        // Late only by its own partition, which had no row: it counts.
        if numbers(following.value().unwrap().to_value()).len() > once.len() {
            break;
        }
    }
}
