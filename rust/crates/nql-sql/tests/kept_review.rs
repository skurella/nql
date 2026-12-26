//! What a review found in kept tables.

use std::sync::Arc;

use nql::change::{diff, Held, Key, Rows};
use nql::package::prelude::*;
use nql::types::value::Object;

#[allow(dead_code)] // not every test reads positions
#[path = "support/kept.rs"]
mod kept;

use kept::Db;

fn at(n: i64) -> Positions {
    Value::Object(Arc::new(Object::from_pairs([("log", Value::Int(n))])))
}

fn shape() -> Shape {
    let fields = vec![field("id", primitive(&PrimitiveType::new("int")))];
    Shape {
        ty: list(record("r", fields).ty()),
        key: None,
        grows: false,
    }
}

/// Rows of one `id` column, each an id and a value.
fn rows(found: &[(i64, i64)]) -> Held {
    let ty = shape().ty;
    let item = &ty.kind.as_list().unwrap().item;
    Held::List(Rows::from_keyed(found.iter().map(|(k, v)| {
        let key = Key::of_value(&Value::Int(*k));
        let row = Held::new(Value::Struct(vec![Value::Int(*v)]), item);
        (key.clone(), key, row)
    })))
}

/// A writer killed in the middle of a commit leaves its journal, which a
/// reader has to roll back.
#[test]
fn a_file_is_read_after_a_killed_writer() {
    let db = Db::sqlite("hot");
    let mut connection = rusqlite::Connection::open(&db.location).unwrap();
    connection
        .execute_batch(
            "CREATE TABLE t (id INTEGER, x TEXT); \
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 5000) \
             INSERT INTO t SELECT i, hex(randomblob(50)) FROM n; PRAGMA cache_size = 5;",
        )
        .unwrap();
    let transaction = connection.transaction().unwrap();
    transaction.execute("UPDATE t SET x = 'new'", []).unwrap();
    // As the files are when the process is killed now.
    let copy = Db::sqlite("hot_copy");
    let journal = |db: &Db| format!("{}-journal", db.location);
    std::fs::copy(&db.location, &copy.location).unwrap();
    std::fs::copy(journal(&db), journal(&copy)).unwrap();
    transaction.rollback().unwrap();
    let (_, found) = copy.rows("t");
    assert_eq!(found.len(), 5000);
    assert!(found.iter().all(|row| row[1] != Value::Text("new".into())));
}

#[test]
fn a_key_given_to_a_table_kept_without_it_is_not_ignored() {
    for db in Db::both("later_key") {
        let key = ("key", serde_json::json!(["id"]));
        let mut replica = db.replica("t", &[]);
        replica.begin(&shape()).unwrap();
        replica.reset(&rows(&[(1, 1)]), &at(0)).unwrap();
        let mut keyed = db.replica("t", std::slice::from_ref(&key));
        let error = keyed.begin(&shape()).unwrap_err().0;
        assert!(error.contains("was made without a key"), "{error}");

        // Replaced, it holds the key; and dropping the key is noticed too.
        let mut replaced = db.replica("t", &[key.clone(), ("replace", true.into())]);
        replaced.begin(&shape()).unwrap();
        let twice = replaced.reset(&rows(&[(1, 7), (2, 7)]), &at(1));
        assert!(twice.unwrap_err().0.contains("two rows have one key"));
        replaced.reset(&rows(&[(1, 7)]), &at(1)).unwrap();
        let mut again = db.replica("t", &[key]);
        assert_eq!(again.begin(&shape()).unwrap(), Some(at(1)));
        let error = db.replica("t", &[]).begin(&shape()).unwrap_err().0;
        assert!(error.contains("has another key: (id)"), "{error}");
    }
}

#[test]
fn the_table_of_positions_is_not_kept() {
    for db in Db::both("positions") {
        for replace in [false, true] {
            let mut replica = db.replica("nq_positions", &[("replace", replace.into())]);
            let error = replica.begin(&shape()).unwrap_err().0;
            assert!(error.contains("holds the positions"), "{error}");
        }
    }
}

#[test]
fn rows_of_long_ids_are_changed_and_removed() {
    for db in Db::both("long_id") {
        let fields = vec![field("w", primitive(&PrimitiveType::new("text")))];
        let ty = list(record("r", fields).ty());
        let item = &ty.kind.as_list().unwrap().item;
        // Ids that are alike for longer than an index entry goes.
        let held = |words: &[(u32, &str)]| {
            Held::List(Rows::from_keyed(words.iter().map(|(n, word)| {
                let long = format!("{}{n}", "x".repeat(5000));
                let id = Key::of_value(&Value::Text(long.into()));
                let row = Value::Struct(vec![Value::Text((*word).into())]);
                (id.clone(), id, Held::new(row, item))
            })))
        };
        let mut replica = db.replica("t", &[]);
        replica
            .begin(&Shape {
                ty: ty.clone(),
                key: None,
                grows: false,
            })
            .unwrap();
        let first = held(&[(1, "a"), (2, "b"), (3, "c")]);
        replica.reset(&first, &at(0)).unwrap();
        let second = held(&[(1, "a"), (2, "B")]);
        replica
            .apply(diff(&first, &second).as_ref(), &at(1))
            .unwrap();
        let mut words: Vec<String> = db
            .kept("t")
            .into_values()
            .map(|row| format!("{:?}", row[0]))
            .collect();
        words.sort();
        let wanted = ["B", "a"].map(|w| format!("{:?}", Value::Text(w.into())));
        assert_eq!(words, wanted);
    }
}

#[test]
fn tables_kept_from_the_same_moment_all_start() {
    for db in Db::both("together") {
        for round in 0..5 {
            db.execute("DROP TABLE IF EXISTS nq_positions");
            std::thread::scope(|scope| {
                let all: Vec<_> = (0..6)
                    .map(|i| {
                        let mut replica = db.replica(&format!("t{round}_{i}"), &[]);
                        scope.spawn(move || {
                            replica.begin(&shape())?;
                            replica.reset(&rows(&[(1, 1)]), &at(0))
                        })
                    })
                    .collect();
                for thread in all {
                    thread.join().unwrap().unwrap();
                }
            });
        }
    }
}
