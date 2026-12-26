//! The state of an engine, a flat keyed list, kept in a table and read back.
//! `cargo test --release -p nql-sql --test state -- --ignored --nocapture`
//! measures it.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

use nql::change::{diff, Held, Key, Rows};
use nql::package::prelude::*;
use nql::types::value::Object;

#[path = "support/kept.rs"]
mod kept;

use kept::Db;

fn standard(name: &str) -> NqlType {
    primitive(&PrimitiveType::new(name))
}

fn at(n: i64) -> Positions {
    Value::Object(Arc::new(Object::from_pairs([("log", Value::Int(n))])))
}

/// The state of an engine: a flat keyed list of entries.
fn state(
    entries: i64,
    rows: &mut BTreeMap<Key, Held>,
    ids: impl Iterator<Item = i64>,
    n: i64,
) -> Shape {
    let fields = vec![
        field("node", standard("text")),
        field("key", standard("bytes")),
        field("value", standard("bytes")),
    ];
    let ty = record("entry", fields).ty();
    for i in ids.take(entries as usize) {
        let node = Value::Text(format!("node{}", i % 7).into());
        let key = Value::Bytes(Key::of_value(&Value::Int(i)).as_bytes().into());
        let value = Value::Bytes(vec![(n % 251) as u8; 40].into());
        let id = Key::of(&[&node, &key]);
        rows.insert(id, Held::new(Value::Struct(vec![node, key, value]), &ty));
    }
    Shape {
        ty: list(ty),
        key: Some(vec!["node".to_string(), "key".to_string()]),
        grows: false,
    }
}

fn entries(rows: &BTreeMap<Key, Held>) -> Held {
    let rows = rows.iter().map(|(k, v)| (k.clone(), k.clone(), v.clone()));
    Held::List(Rows::from_keyed(rows))
}

fn measure(db: &Db, size: i64) {
    let kind = if db.postgres.is_some() {
        "postgres"
    } else {
        "sqlite"
    };
    let mut rows = BTreeMap::new();
    let shape = state(size, &mut rows, 0.., 0);
    let mut value = entries(&rows);
    let mut replica = db.replica("state", &[]);
    replica.begin(&shape).unwrap();
    let start = Instant::now();
    replica.reset(&value, &at(0)).unwrap();
    println!("{kind}: reset of {size} entries: {:?}", start.elapsed());

    // 1,000 changed entries: 800 updated, 100 new, 100 gone.
    let mut times = Vec::new();
    for n in 1..=10 {
        state(800, &mut rows, (0..size).skip((n * 800) as usize), n);
        state(100, &mut rows, size + n * 100.., n);
        let gone: Vec<Key> = rows.keys().take(100).cloned().collect();
        for id in gone {
            rows.remove(&id);
        }
        let next = entries(&rows);
        let change = diff(&value, &next).unwrap();
        value = next;
        let start = Instant::now();
        replica.apply(Some(&change), &at(n)).unwrap();
        times.push(start.elapsed());
    }
    times.sort();
    println!(
        "{kind}: apply of 1,000 changed entries: {:?} (median of 10)",
        times[5]
    );

    let start = Instant::now();
    let found = db.kept("state");
    println!(
        "{kind}: loading {} entries: {:?}",
        found.len(),
        start.elapsed()
    );
    assert_eq!(found.len(), rows.len());
    for (id, row) in &rows {
        let Value::Struct(cells) = row.to_value() else {
            panic!("a row");
        };
        assert_eq!(found[id.as_bytes()], cells);
    }
    let mut again = db.replica("state", &[]);
    assert_eq!(again.begin(&shape).unwrap(), Some(at(10)));
}

#[test]
fn state_is_kept_and_loaded() {
    for db in Db::both("state") {
        measure(&db, 3000);
    }
}

#[test]
#[ignore = "a measurement"]
fn measure_state() {
    for db in Db::both("measure") {
        measure(&db, 100_000);
    }
}
