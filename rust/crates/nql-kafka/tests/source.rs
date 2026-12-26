mod common;

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use common::*;
use nql::package::prelude::*;
use rdkafka::producer::Producer;

const ROW: &str = "struct(n: int, text: text)";

fn row(n: i64) -> String {
    // Records of different sizes, some long.
    let text = "x".repeat((n % 7) as usize * if n % 101 == 0 { 200 } else { 3 });
    format!("{{\"n\": {n}, \"text\": \"{text}\"}}")
}

fn number(row: &Value) -> i64 {
    match row {
        Value::Struct(fields) => match fields[0] {
            Value::Int(n) => n,
            ref other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    }
}

/// 100k records, uneven over three partitions.
#[test]
fn reads_follows_and_resumes() {
    let Some(brokers) = brokers() else { return };
    let topic = create(&brokers, "many", 3);
    let values: Vec<String> = (0..100_000).map(row).collect();
    let started = Instant::now();
    produce(
        &brokers,
        &topic,
        values.iter().enumerate().map(|(n, value)| Sent {
            time: 1_700_000_000_000 + n as i64,
            ..sent([0, 0, 0, 1, 1, 2][n % 6], value)
        }),
    );
    eprintln!("produced 100000 in {:?}", started.elapsed());

    let typed = || source(&brokers, &topic, Options::new().with("type", ROW));
    let started = Instant::now();
    let rows = read(&typed());
    eprintln!("read {} in {:?}", rows.len(), started.elapsed());
    assert_eq!(rows.len(), 100_000);
    // Partition by partition, each in order.
    let partition = |n: i64| [0, 0, 0, 1, 1, 2][n as usize % 6];
    let order: Vec<(i32, i64)> = rows
        .iter()
        .map(|r| (partition(number(r)), number(r)))
        .collect();
    assert!(order.windows(2).all(|pair| pair[0] < pair[1]));

    let started = Instant::now();
    let mut followed = BTreeMap::new();
    let mut commits = follow(&typed(), None);
    let end = appended(&mut *commits, &mut followed, 100_000);
    eprintln!("followed {} in {:?}", followed.len(), started.elapsed());
    // In the order of their ids, the rows are those of a read.
    assert_eq!(followed.values().cloned().collect::<Vec<_>>(), rows);

    // Stopped after some commits and resumed, again and again.
    let mut resumed = BTreeMap::new();
    let mut position = None;
    let mut commits_taken = 1;
    while resumed.len() < 100_000 {
        let mut commits = follow(&typed(), position.as_ref());
        for _ in 0..commits_taken {
            let commit = commits.next(NOW).unwrap();
            for (_, change) in commit.changes {
                let TableChange::Append { rows, .. } = change else {
                    panic!("not an append");
                };
                for (id, row) in rows {
                    assert!(resumed.insert(id, row).is_none(), "a row came twice");
                }
            }
            position = commit.position;
        }
        commits_taken += 2;
    }
    assert_eq!(resumed, followed);

    // What is appended is followed.
    let more = row(100_000);
    produce(&brokers, &topic, [sent(2, &more)]);
    appended(&mut *commits, &mut followed, 100_001);
    let mut commits = follow(&typed(), Some(&end));
    let mut after = BTreeMap::new();
    appended(&mut *commits, &mut after, 1);
    assert_eq!(number(after.values().next().unwrap()), 100_000);
}

#[test]
fn the_partition_furthest_behind_comes_first() {
    let Some(brokers) = brokers() else { return };
    let topic = create(&brokers, "behind", 2);
    let value = row(1);
    let at = |partition: i32, minute: i64| Sent {
        time: 1_700_000_000_000 + minute * 60_000,
        ..sent(partition, &value)
    };
    // Partition 1 is ahead of partition 0 by hours.
    let records = (0..30_000).map(|n| at(n % 2, i64::from(n / 2) + i64::from(n % 2) * 600));
    produce(&brokers, &topic, records);
    let source = source(&brokers, &topic, Options::new().with("type", ROW));
    let mut commits = follow(&source, None);
    let mut taken = [0i64, 0];
    while taken.iter().sum::<i64>() < 30_000 {
        for (_, change) in commits.next(NOW).unwrap().changes {
            let TableChange::Append { part, rows } = change else {
                panic!("not an append");
            };
            taken[part as usize] += rows.len() as i64;
        }
        // Minute m of partition 1 is minute m + 600 of partition 0.
        let minutes = [taken[0], taken[1] + 600];
        if taken[0] < 15_000 {
            assert!(minutes[1] <= minutes[0].max(600) + 1, "{taken:?}");
        }
    }
}

#[test]
fn transactions_new_partitions_and_retention() {
    let Some(brokers) = brokers() else { return };
    let topic = create(&brokers, "txn", 2);
    let source = || source(&brokers, &topic, Options::new().with("type", ROW));
    let values: Vec<String> = (0..10).map(row).collect();
    let writer = producer(&brokers, Some(&unique("writer")));
    let wait = Duration::from_secs(30);
    let write = |from: usize, commit: bool| {
        writer.begin_transaction().unwrap();
        for (n, value) in values.iter().enumerate().skip(from).take(2) {
            send(&writer, &topic, &sent((n % 2) as i32, value));
        }
        writer.flush(wait).unwrap();
        match commit {
            true => writer.commit_transaction(wait).unwrap(),
            false => writer.abort_transaction(wait).unwrap(),
        }
    };
    write(0, true);
    write(2, false);
    write(4, true);

    let numbers = |rows: &BTreeMap<Id, Value>| {
        let mut numbers: Vec<i64> = rows.values().map(number).collect();
        numbers.sort_unstable();
        numbers
    };
    assert_eq!(read(&source()).len(), 4);
    let mut rows = BTreeMap::new();
    let mut commits = follow(&source(), None);
    let position = appended(&mut *commits, &mut rows, 4);
    assert_eq!(numbers(&rows), [0, 1, 4, 5]);

    // From a position before an aborted and an open transaction.
    write(2, false);
    writer.begin_transaction().unwrap();
    send(&writer, &topic, &sent(0, &values[6]));
    writer.flush(wait).unwrap();
    assert_eq!(read(&source()).len(), 4);
    let mut after = BTreeMap::new();
    let mut resumed = follow(&source(), Some(&position));
    for _ in 0..5 {
        // Only that the partitions are there, if anything.
        for (_, change) in resumed.next(NOW).unwrap().changes {
            assert!(matches!(change, TableChange::Append { rows, .. } if rows.is_empty()));
        }
    }
    writer.commit_transaction(wait).unwrap();
    appended(&mut *resumed, &mut after, 1);
    assert_eq!(numbers(&after), [6]);
    appended(&mut *commits, &mut rows, 5);

    add_partitions(&brokers, &topic, 3);
    produce(&brokers, &topic, [sent(2, &values[7])]);
    appended(&mut *commits, &mut rows, 6);
    assert_eq!(numbers(&rows), [0, 1, 4, 5, 6, 7]);

    delete_records(&brokers, &topic, 0, 3);
    let feed = source().reader.feed().unwrap();
    let wanted = [Wanted {
        table: feed.table.clone(),
        fields: None,
    }];
    let zero = Value::Object(std::sync::Arc::new(nql::types::value::Object::from_pairs(
        [("0", Value::Int(1))],
    )));
    let error = feed
        .log
        .open(&wanted, Some(&zero), &Run::new())
        .err()
        .unwrap();
    assert!(error.0.contains("offset 1 has been deleted"), "{error}");
}

#[test]
fn values_keys_tombstones_and_bad_json() {
    let Some(brokers) = brokers() else { return };
    let topic = create(&brokers, "values", 1);
    let good = row(3);
    produce(
        &brokers,
        &topic,
        [
            Sent {
                key: Some("a"),
                ..sent(0, &good)
            },
            sent(0, "{oops"),
            sent(0, "{\"n\": \"three\", \"text\": \"\"}"),
            Sent {
                key: Some("a"),
                value: None,
                ..sent(0, "")
            },
        ],
    );
    let typed = |ty: &str| source(&brokers, &topic, Options::new().with("type", ty));
    let error = |value: &Value| match value {
        Value::Error(message) => message.to_string(),
        other => panic!("{other:?}"),
    };
    let rows = read(&typed(ROW));
    assert_eq!(number(&rows[0]), 3);
    assert!(error(&rows[1]).contains("@1:1:2"), "{rows:?}");
    let Value::Struct(fields) = &rows[2] else {
        panic!("{rows:?}");
    };
    error(&fields[0]);
    assert!(error(&rows[3]).contains("tombstone"));
    assert_eq!(read(&typed(&format!("{ROW}?")))[3], Value::Null);

    let text = source(&brokers, &topic, Options::new().with("format", "text"));
    assert_eq!(read(&text)[1], Value::Text("{oops".into()));

    let records = source(
        &brokers,
        &topic,
        Options::new().with("record", true).with("type", ROW),
    );
    let rows = read(&records);
    let Value::Struct(first) = &rows[0] else {
        panic!("{rows:?}");
    };
    assert_eq!(first[0], Value::Text("a".into()));
    assert_eq!(number(&first[1]), 3);
    assert_eq!(first[2..4], [Value::Int(0), Value::Int(0)]);
    let Value::Struct(last) = &rows[3] else {
        panic!("{rows:?}");
    };
    assert_eq!(last[1], Value::Null);

    // One partition: rows only come, each after the last.
    assert!(typed(ROW).reader.feed().unwrap().grows);
    let latest = source(&brokers, &topic, Options::new().with("from", "latest"));
    assert_eq!(read(&latest), []);

    let missing = open(Options::at(&format!("kafka://{brokers}/no-such-topic")));
    assert!(missing.err().unwrap().0.contains("no topic"));
}
