mod common;

use std::collections::BTreeMap;
use std::io::BufRead;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::*;
use nql::change::{diff, Held, Rows};
use nql::package::prelude::*;
use nql::session::Session;
use nql::types::value::Object;

const ROW: &str = "struct(id: int, name: text, tags: list(int))";

fn list_type() -> NqlType {
    Session::new().parse_type(&format!("list({ROW})")).unwrap()
}

fn row(id: i64, k: i64) -> Value {
    let name = format!("n{}-{}", id, (id + k / 3) % 4);
    let tags = (0..(id + k / 2) % 3).map(Value::Int).collect();
    Value::Struct(vec![
        Value::Int(id),
        Value::Text(name.into()),
        Value::List(tags),
    ])
}

/// The value after `k` steps: rows come, go and change.
fn value(k: i64) -> Held {
    let ty = list_type();
    let item = nql::types::ty::element_of(&ty);
    let ids = (0..40).filter(|id| (id * 7 + k) % 5 != 0);
    Held::List(Rows::from_keyed(ids.map(|id| {
        let key = Id::of_value(&Value::Int(id));
        (key.clone(), key, Held::new(row(id, k), item))
    })))
}

fn at(k: i64) -> Positions {
    Value::Object(Arc::new(Object::from_pairs([("src", Value::Int(k))])))
}

fn step_of(positions: &Positions) -> i64 {
    match positions {
        Value::Object(object) => match object.get("src") {
            Some(Value::Int(k)) => *k,
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    }
}

fn shape() -> Shape {
    Shape {
        ty: list_type(),
        key: Some(vec!["id".to_string()]),
        grows: false,
    }
}

fn keep(brokers: &str, topic: &str, format: &str) -> Box<dyn Replica> {
    let options = Options::at(&format!("kafka://{brokers}/{topic}"))
        .with("format", format)
        .with("name", format!("nq.{topic}"));
    nql_kafka::package().keep(options).unwrap()
}

fn advance(replica: &mut dyn Replica, k: i64) {
    let change = diff(&value(k), &value(k + 1));
    replica.apply(change.as_ref(), &at(k + 1)).unwrap();
}

fn records(brokers: &str, topic: &str) -> usize {
    read(&source(
        brokers,
        topic,
        Options::new().with("format", "text"),
    ))
    .len()
}

/// What compaction would leave of a topic of one partition.
fn compacted(brokers: &str, topic: &str) -> BTreeMap<String, String> {
    let options = Options::new().with("format", "text").with("record", true);
    let mut held = BTreeMap::new();
    for record in read(&source(brokers, topic, options)) {
        let Value::Struct(fields) = record else {
            panic!("not a record");
        };
        let Value::Text(key) = &fields[0] else {
            panic!("no key");
        };
        match &fields[1] {
            Value::Text(value) => held.insert(key.to_string(), value.to_string()),
            _ => held.remove(&**key),
        };
    }
    held
}

fn expected(k: i64) -> BTreeMap<String, String> {
    let ty = list_type();
    let item = nql::types::ty::element_of(&ty);
    let Value::List(rows) = value(k).to_value() else {
        panic!("a list");
    };
    rows.iter()
        .map(|row| {
            let Value::Struct(fields) = row else {
                panic!("a row");
            };
            let Value::Int(id) = fields[0] else {
                panic!("an id");
            };
            let json = nql_json::to_json(item, row, nql_json::Style::Compact);
            (format!("{{\"id\":{id}}}"), json)
        })
        .collect()
}

#[test]
fn upserts_tombstones_restarts_and_fencing() {
    let Some(brokers) = brokers() else { return };
    let topic = unique("kept");
    let mut first = keep(&brokers, &topic, "json");
    assert_eq!(first.begin(&shape()).unwrap(), None);
    first.reset(&value(0), &at(0)).unwrap();
    assert_eq!(compacted(&brokers, &topic), expected(0));
    let started = Instant::now();
    for k in 0..30 {
        advance(&mut *first, k);
    }
    eprintln!("30 changes in {:?}", started.elapsed());
    assert_eq!(compacted(&brokers, &topic), expected(30));

    // A second writer of the name takes over, and the first cannot commit.
    let mut second = keep(&brokers, &topic, "json");
    let positions = second.begin(&shape()).unwrap().unwrap();
    assert_eq!(step_of(&positions), 30);
    let change = diff(&value(30), &value(31));
    let error = first.apply(change.as_ref(), &at(31)).unwrap_err();
    assert!(error.0.contains("another writer"), "{error}");
    assert_eq!(compacted(&brokers, &topic), expected(30));
    // The whole value again writes nothing the topic holds already.
    let count = records(&brokers, &topic);
    second.reset(&value(30), &positions).unwrap();
    assert_eq!(records(&brokers, &topic), count);
    advance(&mut *second, 30);
    assert_eq!(compacted(&brokers, &topic), expected(31));

    // Without positions to go on from, the whole value is made to hold.
    second.reset(&value(77), &at(77)).unwrap();
    assert_eq!(compacted(&brokers, &topic), expected(77));
    second.finish().unwrap();

    let events = unique("events");
    let mut debezium = keep(&brokers, &events, "debezium");
    debezium.begin(&shape()).unwrap();
    debezium.reset(&value(0), &at(0)).unwrap();
    for k in 0..12 {
        advance(&mut *debezium, k);
    }
    let options = Options::new().with("format", "debezium").with("type", ROW);
    let read_back = read(&source(&brokers, &events, options));
    assert_eq!(Value::List(read_back), value(12).to_value());
}

/// Run by the test below in a process of its own, which is then killed.
#[test]
fn writes_until_killed() {
    let (Some(brokers), Ok(topic)) = (brokers(), std::env::var("NQL_TEST_KAFKA_CHILD")) else {
        return;
    };
    let mut replica = keep(&brokers, &topic, "json");
    replica.begin(&shape()).unwrap();
    replica.reset(&value(0), &at(0)).unwrap();
    eprintln!("writing");
    for k in 0..=i64::MAX {
        advance(&mut *replica, k);
    }
}

#[test]
fn a_killed_replica_goes_on() {
    let Some(brokers) = brokers() else { return };
    for wait in [0, 130, 700] {
        let topic = unique("killed");
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["writes_until_killed", "--exact", "--nocapture"])
            .env("NQL_TEST_KAFKA_CHILD", &topic)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let lines = std::io::BufReader::new(child.stderr.take().unwrap()).lines();
        assert!(lines
            .map_while(std::result::Result::ok)
            .any(|line| line == "writing"));
        std::thread::sleep(Duration::from_millis(wait));
        child.kill().unwrap();
        child.wait().unwrap();

        let mut replica = keep(&brokers, &topic, "json");
        let k = step_of(&replica.begin(&shape()).unwrap().expect("positions"));
        eprintln!("killed {wait} ms after its first commit, at step {k}");
        // Records and positions agree.
        assert_eq!(compacted(&brokers, &topic), expected(k));
        replica.reset(&value(k), &at(k)).unwrap();
        for k in k..k + 10 {
            advance(&mut *replica, k);
        }
        assert_eq!(compacted(&brokers, &topic), expected(k + 10));
    }
}

#[test]
fn rows_that_only_come_and_logs_of_changes() {
    let Some(brokers) = brokers() else { return };
    let ty = list_type();
    let item = nql::types::ty::element_of(&ty);
    let rows = |count: i64| {
        Held::List(Rows::from_keyed((0..count).map(|id| {
            let key = Id::of_value(&Value::Int(id));
            (key.clone(), key, Held::new(row(id, 0), item))
        })))
    };
    let topic = unique("appended");
    let only_come = Shape {
        ty: ty.clone(),
        key: None,
        grows: true,
    };
    let mut replica = keep(&brokers, &topic, "json");
    assert_eq!(replica.begin(&only_come).unwrap(), None);
    replica.reset(&rows(2), &at(2)).unwrap();
    let change = diff(&rows(2), &rows(5));
    replica.apply(change.as_ref(), &at(5)).unwrap();
    let written = read(&source(&brokers, &topic, Options::new().with("type", ROW)));
    assert_eq!(Value::List(written), rows(5).to_value());
    let mut again = keep(&brokers, &topic, "json");
    assert_eq!(step_of(&again.begin(&only_come).unwrap().unwrap()), 5);
    // Rows that are there already are not written again.
    again.reset(&rows(5), &at(5)).unwrap();
    let change = diff(&rows(5), &rows(6));
    again.apply(change.as_ref(), &at(6)).unwrap();
    let written = read(&source(&brokers, &topic, Options::new()));
    assert_eq!(written.len(), 6);

    // The lines of a log of changes, in a topic.
    let log = unique("log");
    let mut replica = keep(&brokers, &log, "changes");
    replica.begin(&shape()).unwrap();
    replica.reset(&value(0), &at(0)).unwrap();
    advance(&mut *replica, 0);
    replica.finish().unwrap();
    let mut replica = keep(&brokers, &log, "changes");
    assert_eq!(step_of(&replica.begin(&shape()).unwrap().unwrap()), 1);
    replica.reset(&value(1), &at(1)).unwrap();
    advance(&mut *replica, 1);
    let options = Options::new().with("format", "text");
    let lines: String = read(&source(&brokers, &log, options))
        .iter()
        .map(|line| match line {
            Value::Text(line) => format!("{line}\n"),
            other => panic!("{other:?}"),
        })
        .collect();
    let file = std::env::temp_dir().join(unique("changes"));
    std::fs::write(&file, lines).unwrap();
    let session = Session::new();
    let parse = |text: &str| {
        session
            .parse_type(text)
            .map_err(|e| PackageError::new(e.message))
    };
    let options = Options::at(file.to_str().unwrap());
    let replayed = nql_changes::package()
        .open(options, &Context::new(&parse))
        .unwrap();
    let replayed = replayed
        .reader
        .read(&[Vec::new()], &Default::default(), &Run::new());
    assert_eq!(
        Value::List(replayed.unwrap().collect_rows().unwrap()),
        value(2).to_value()
    );
    std::fs::remove_file(file).unwrap();
}

#[test]
fn a_result_is_written_whole_or_not_at_all() {
    let Some(brokers) = brokers() else { return };
    let topic = unique("result");
    let ty = list_type();
    let writer = |key: &str| {
        let options = Options::at(&format!("kafka://{brokers}/{topic}")).with("key", key);
        nql_kafka::package().create(options).unwrap()
    };
    let rows: Vec<Value> = (0..3).map(|id| row(id, 0)).collect();
    let mut failed = writer("id");
    failed.begin(&ty).unwrap();
    failed.write(rows.clone()).unwrap();
    failed.abort();
    assert!(writer("nothing").begin(&ty).is_err());
    let mut done = writer("id");
    done.begin(&ty).unwrap();
    done.write(rows).unwrap();
    assert_eq!(done.finish().unwrap().rows, 3);
    let held = compacted(&brokers, &topic);
    assert_eq!(
        held.keys().collect::<Vec<_>>(),
        ["{\"id\":0}", "{\"id\":1}", "{\"id\":2}"]
    );
}

/// Without a field that names a row, the row's id is its record's key.
#[test]
fn ids_are_record_keys() {
    let Some(brokers) = brokers() else { return };
    let topic = unique("ids");
    let ty = list_type();
    let item = nql::types::ty::element_of(&ty);
    let text = |t: &str| Id::of_value(&Value::Text(t.into()));
    let ids = [
        Id::tuple(&[text("a")]),
        Id::tuple(&[text("b"), Id::of_value(&Value::Int(2))]),
    ];
    let held = Held::List(Rows::from_keyed(
        ids.map(|id| (id.clone(), id, Held::new(row(1, 0), item))),
    ));
    let mut replica = keep(&brokers, &topic, "json");
    let unnamed = Shape {
        ty: ty.clone(),
        key: None,
        grows: false,
    };
    replica.begin(&unnamed).unwrap();
    replica.reset(&held, &at(0)).unwrap();
    let held = compacted(&brokers, &topic);
    assert_eq!(held.keys().collect::<Vec<_>>(), ["\"a\"", "[\"b\",2]"]);
}
