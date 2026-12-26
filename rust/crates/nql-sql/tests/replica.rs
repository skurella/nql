//! Tables kept equal to a value that changes, in SQLite and, where
//! `NQL_TEST_POSTGRES` names a server, in Postgres.

use std::collections::BTreeMap;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use nql::change::{diff, Held, Key, Rows};
use nql::package::prelude::*;
use nql::types::value::Object;
use nql_sql::json_value;

#[path = "support/kept.rs"]
mod kept;

use kept::Db;

struct Random(u64);

impl Random {
    fn below(&mut self, n: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (self.0 >> 33) % n
    }

    fn text(&mut self) -> Value {
        let texts = [
            "",
            "a",
            "tab\there",
            "new\nline",
            "q\"uote'",
            "back\\slash",
            "héllo😀",
        ];
        Value::Text(texts[self.below(texts.len() as u64) as usize].into())
    }

    fn maybe(&mut self, value: impl FnOnce(&mut Random) -> Value) -> Value {
        match self.below(4) {
            0 => Value::Null,
            _ => value(self),
        }
    }
}

fn standard(name: &str) -> NqlType {
    primitive(&PrimitiveType::new(name))
}

fn line_type() -> NqlType {
    let fields = vec![field("n", standard("int")), field("s", standard("text"))];
    record("line", fields).ty()
}

/// The rows' type, with nested columns or without.
fn row_type(nested: bool) -> NqlType {
    let mut fields = vec![
        field("id", standard("int")),
        field("name", optional(standard("text"))),
        field("ratio", optional(standard("float"))),
        field("price", standard("decimal")),
        field("ok", standard("bool")),
        field("raw", standard("bytes")),
        field("day", standard("date")),
        field("at", optional(standard("timestamp"))),
    ];
    if nested {
        fields.push(field("lines", list(line_type())));
        fields.push(field("info", standard("dynamic")));
    }
    record("row", fields).ty()
}

/// One row; its `n`th cell is as `held` has it unless a new one is drawn.
fn row(random: &mut Random, id: i64, old: Option<&Held>, nested: bool) -> Held {
    let mut cells = vec![
        Value::Int(id),
        random.maybe(Random::text),
        random.maybe(|r| Value::Float(r.below(100) as f64 / 4.0)),
        Value::Decimal(format!("{}.25", random.below(1000)).parse().unwrap()),
        Value::Bool(random.below(2) == 0),
        Value::Bytes(
            (0..random.below(5))
                .map(|b| b as u8)
                .collect::<Vec<_>>()
                .into(),
        ),
        Value::Date(19_000 + random.below(1000) as i32),
        random.maybe(|r| {
            Value::Timestamp(nql::types::time::Timestamp::from_micros(
                r.below(1 << 50) as i64
            ))
        }),
    ];
    if nested {
        let lines: Vec<Value> = (0..random.below(4))
            .map(|n| Value::Struct(vec![Value::Int(n as i64), random.text()]))
            .collect();
        cells.push(Value::List(lines));
        let pairs =
            (0..random.below(3)).map(|k| (format!("k{k}"), Value::Int(random.below(3) as i64)));
        cells.push(Value::Object(Arc::new(Object::from_pairs(pairs))));
    }
    // Most cells of a changed row stay as they were.
    let ty = row_type(nested);
    let new = Held::new(Value::Struct(cells), &ty);
    let (Some(Held::Struct(old)), Held::Struct(new)) = (old, &new) else {
        return new;
    };
    let cells = old.iter().zip(new.iter()).map(|(old, new)| {
        let changed = random.below(5) == 0;
        if changed {
            new.clone()
        } else {
            old.clone()
        }
    });
    Held::Struct(cells.collect())
}

fn value(rows: &BTreeMap<i64, Held>) -> Held {
    let rows = rows.iter().map(|(id, row)| {
        let key = Key::of_value(&Value::Int(*id));
        (key.clone(), key, row.clone())
    });
    Held::List(Rows::from_keyed(rows))
}

/// Inserts, updates and removals of rows.
fn mutate(random: &mut Random, rows: &mut BTreeMap<i64, Held>, nested: bool) {
    for _ in 0..random.below(8) {
        let id = random.below(40) as i64;
        match random.below(4) {
            0 => {
                rows.remove(&id);
            }
            _ => {
                let new = row(random, id, rows.get(&id), nested);
                rows.insert(id, new);
            }
        }
    }
}

/// A value written in one way, whatever the order of objects' keys.
fn canonical(value: &Value) -> String {
    match value {
        Value::Object(object) => {
            let mut pairs: Vec<String> = object
                .iter()
                .map(|(k, v)| format!("{k}:{}", canonical(v)))
                .collect();
            pairs.sort();
            format!("{{{}}}", pairs.join(","))
        }
        Value::List(items) | Value::Struct(items) => {
            let items: Vec<String> = items.iter().map(canonical).collect();
            format!("[{}]", items.join(","))
        }
        other => format!("{other:?}"),
    }
}

/// The rows of a table as the value says they are.
fn check(db: &Db, table: &str, rows: &BTreeMap<i64, Held>) {
    let kept = db.kept(table);
    assert_eq!(kept.len(), rows.len());
    let ty = row_type(true);
    for (id, row) in rows {
        let found = &kept[Key::of_value(&Value::Int(*id)).as_bytes()];
        let Value::Struct(cells) = row.to_value() else {
            panic!("a row");
        };
        let types = &ty.kind.as_struct().unwrap().fields;
        for ((cell, found), field) in cells.iter().zip(found).zip(types) {
            if ["lines", "info"].contains(&field.name.as_str()) {
                // Held as JSON.
                let expected = nql_sql::json_text(cell, &field.ty).unwrap();
                let found = match found {
                    Value::Text(text) => json_value(text.as_bytes()).unwrap(),
                    other => other.clone(),
                };
                let expected = json_value(expected.as_bytes()).unwrap();
                assert_eq!(canonical(&found), canonical(&expected), "{}", field.name);
            } else {
                assert_eq!(found, cell, "{} of row {id}", field.name);
            }
        }
    }
}

fn shape(nested: bool) -> Shape {
    Shape {
        ty: list(row_type(nested)),
        key: None,
        grows: false,
    }
}

fn at(n: i64) -> Positions {
    Value::Object(Arc::new(Object::from_pairs([("log", Value::Int(n))])))
}

#[test]
fn a_table_follows_random_changes() {
    for db in Db::both("random") {
        for nested in [false, true] {
            let table = if nested { "nested" } else { "flat" };
            let mut random = Random(5);
            let mut rows = BTreeMap::new();
            mutate(&mut random, &mut rows, nested);
            let mut replica = db.replica(table, &[]);
            assert_eq!(replica.begin(&shape(nested)).unwrap(), None);
            replica.reset(&value(&rows), &at(0)).unwrap();
            check(&db, table, &rows);
            for step in 1..=150 {
                let before = value(&rows);
                mutate(&mut random, &mut rows, nested);
                let change = diff(&before, &value(&rows));
                replica.apply(change.as_ref(), &at(step)).unwrap();
                if step % 10 == 0 {
                    check(&db, table, &rows);
                    assert_eq!(db.positions(table), at(step));
                }
                // Another run goes on where the columns hold all of the value,
                // and starts over where they hold nested values.
                if step % 50 == 0 {
                    replica.finish().unwrap();
                    replica = db.replica(table, &[]);
                    let found = replica.begin(&shape(nested)).unwrap();
                    assert_eq!(found, (!nested).then(|| at(step)));
                    if nested {
                        replica.reset(&value(&rows), &at(step)).unwrap();
                        // Written anew with nothing changed.
                        assert_eq!(replica.finish().unwrap().rows, 0);
                    }
                    check(&db, table, &rows);
                }
            }
        }
    }
}

/// Where the ids are made of the column `id`, it is the primary key.
#[test]
fn a_keyed_table_follows_random_changes() {
    for db in Db::both("keyed") {
        let keyed = || Shape {
            key: Some(vec!["id".to_string()]),
            ..shape(false)
        };
        let mut random = Random(9);
        let mut rows = BTreeMap::new();
        mutate(&mut random, &mut rows, false);
        let mut replica = db.replica("flat", &[]);
        assert_eq!(replica.begin(&keyed()).unwrap(), None);
        replica.reset(&value(&rows), &at(0)).unwrap();
        for step in 1..=60 {
            let before = value(&rows);
            mutate(&mut random, &mut rows, false);
            let change = diff(&before, &value(&rows));
            replica.apply(change.as_ref(), &at(step)).unwrap();
            if step % 20 == 0 {
                check(&db, "flat", &rows);
                replica.finish().unwrap();
                replica = db.replica("flat", &[]);
                assert_eq!(replica.begin(&keyed()).unwrap(), Some(at(step)));
            }
        }
        assert!(!db.rows("flat").0.contains(&"nq_id".to_string()));
    }
}

#[test]
fn one_writer_and_one_key() {
    for db in Db::both("fence") {
        let mut random = Random(1);
        let rows: BTreeMap<i64, Held> = (0..3)
            .map(|i| (i, row(&mut random, i, None, false)))
            .collect();
        let mut first = db.replica("t", &[("key", "id".into())]);
        first.begin(&shape(false)).unwrap();
        first.reset(&value(&rows), &at(0)).unwrap();

        let mut second = db.replica("t", &[("key", "id".into())]);
        assert_eq!(second.begin(&shape(false)).unwrap(), Some(at(0)));
        second.apply(None, &at(1)).unwrap();
        let error = first.apply(None, &at(2)).unwrap_err().0;
        assert!(error.contains("another process keeps the table"), "{error}");
        assert_eq!(db.positions("t"), at(1));

        // Two starts of a table that is not there: one wins.
        let mut one = db.replica("u", &[("key", "id".into())]);
        let mut other = db.replica("u", &[("key", "id".into())]);
        one.begin(&shape(false)).unwrap();
        other.begin(&shape(false)).unwrap();
        one.reset(&value(&rows), &at(0)).unwrap();
        let error = other.reset(&value(&rows), &at(0)).unwrap_err().0;
        assert!(error.contains("another process"), "{error}");

        // Two rows of one key: nothing of the commit is written.
        let mut twice = rows.clone();
        let mut copy = row(&mut random, 9, None, false);
        if let Held::Struct(cells) = &copy {
            let mut cells = cells.to_vec();
            cells[0] = Held::Value(Value::Int(1));
            copy = Held::Struct(cells.into());
        }
        twice.insert(9, copy);
        let change = diff(&value(&rows), &value(&twice));
        let error = second.apply(change.as_ref(), &at(5)).unwrap_err().0;
        assert!(error.contains("two rows have one key"), "{error}");
        assert!(error.contains('1'), "{error}");
        assert_eq!(db.positions("t"), at(1));
        check(&db, "t", &rows);

        // Rows may trade keys in one commit.
        let mut traded = rows.clone();
        for (id, key) in [(0, 2), (2, 0)] {
            let Held::Struct(cells) = &rows[&id] else {
                panic!("a row");
            };
            let mut cells = cells.to_vec();
            cells[0] = Held::Value(Value::Int(key));
            traded.insert(id, Held::Struct(cells.into()));
        }
        let change = diff(&value(&rows), &value(&traded));
        second.apply(change.as_ref(), &at(6)).unwrap();
        check(&db, "t", &traded);
    }
}

#[test]
fn only_its_own_tables() {
    for db in Db::both("own") {
        db.execute("CREATE TABLE t (id int); INSERT INTO t VALUES (1)");
        let error = db
            .replica("t", &[("key", "id".into())])
            .begin(&shape(false))
            .unwrap_err()
            .0;
        assert!(error.contains("was not made by nq"), "{error}");
        assert!(error.contains("replace: true"), "{error}");

        // Replaced at the first write, not before.
        let mut replica = db.replica("t", &[("replace", true.into()), ("key", "id".into())]);
        assert_eq!(replica.begin(&shape(false)).unwrap(), None);
        assert_eq!(db.rows("t").1.len(), 1);
        let mut random = Random(2);
        let rows: BTreeMap<i64, Held> = [(7, row(&mut random, 7, None, false))].into();
        replica.reset(&value(&rows), &at(0)).unwrap();
        check(&db, "t", &rows);

        // Its own table of another shape.
        let error = db
            .replica("t", &[("key", "id".into())])
            .begin(&shape(true))
            .unwrap_err()
            .0;
        assert!(error.contains("has other columns"), "{error}");

        // A table that was dropped is made again.
        db.execute("DROP TABLE t");
        let mut replica = db.replica("t", &[("key", "id".into())]);
        assert_eq!(replica.begin(&shape(false)).unwrap(), None);
        replica.reset(&value(&rows), &at(1)).unwrap();
        check(&db, "t", &rows);
    }
}

#[test]
fn lists_of_scalars_single_values_and_null_rows() {
    for db in Db::both("shapes") {
        let shaped = |ty| Shape {
            ty,
            key: None,
            grows: false,
        };
        let mut scalars = db.replica("scalars", &[]);
        let ty = list(optional(standard("int")));
        scalars.begin(&shaped(ty.clone())).unwrap();
        let held = |values: &[Value]| Held::new(Value::List(values.to_vec()), &ty);
        let first = held(&[Value::Int(1), Value::Null, Value::Int(3)]);
        scalars.reset(&first, &at(0)).unwrap();
        let second = held(&[Value::Int(1), Value::Int(2)]);
        scalars
            .apply(diff(&first, &second).as_ref(), &at(1))
            .unwrap();
        let values: Vec<Value> = db
            .kept("scalars")
            .into_values()
            .map(|mut r| r.remove(0))
            .collect();
        assert_eq!(values, [Value::Int(1), Value::Int(2)]);

        let mut one = db.replica("one", &[]);
        let ty = standard("int");
        one.begin(&shaped(ty.clone())).unwrap();
        one.reset(&Held::Value(Value::Int(1)), &at(0)).unwrap();
        let change = nql::change::Change::Set(Held::Value(Value::Int(2)));
        one.apply(Some(&change), &at(1)).unwrap();
        assert_eq!(
            db.kept("one").into_values().next().unwrap(),
            [Value::Int(2)]
        );

        let mut nulls = db.replica("nulls", &[]);
        let fields = vec![field("a", standard("int"))];
        let ty = list(optional(record("r", fields).ty()));
        nulls.begin(&shaped(ty.clone())).unwrap();
        let held = |values: &[Value]| Held::new(Value::List(values.to_vec()), &ty);
        let row = Value::Struct(vec![Value::Int(1)]);
        let first = held(std::slice::from_ref(&row));
        nulls.reset(&first, &at(0)).unwrap();
        let second = held(&[Value::Null]);
        nulls.apply(diff(&first, &second).as_ref(), &at(1)).unwrap();
        assert_eq!(
            db.kept("nulls").into_values().next().unwrap(),
            [Value::Null]
        );
    }
}

// --- A killed process --------------------------------------------------------

const ROWS: i64 = 3000;

fn generation(n: i64) -> (Shape, Held) {
    let fields = vec![field("id", standard("int")), field("g", standard("int"))];
    let shape = Shape {
        ty: list(record("r", fields).ty()),
        key: None,
        grows: false,
    };
    let rows = (0..ROWS).map(|id| Value::Struct(vec![Value::Int(id), Value::Int(n)]));
    let value = Held::new(Value::List(rows.collect()), &shape.ty);
    (shape, value)
}

/// Applies one generation after another, until it is killed. Run by
/// `a_killed_apply_leaves_positions_and_rows_agreeing` only.
#[test]
fn child_applies() {
    let Ok(location) = std::env::var("NQ_CHILD") else {
        return;
    };
    let db = Db {
        postgres: location.starts_with("postgres").then(Default::default),
        location,
    };
    let mut replica = db.replica("t", &[("key", "id".into())]);
    let (shape, _) = generation(0);
    let found = replica.begin(&shape).unwrap();
    let mut n = match found {
        Some(Value::Object(at)) => match at.iter().next() {
            Some((_, Value::Int(n))) => *n,
            _ => panic!("positions"),
        },
        _ => {
            replica.reset(&generation(0).1, &at(0)).unwrap();
            0
        }
    };
    let mut value = generation(n).1;
    loop {
        n += 1;
        let next = generation(n).1;
        replica.apply(diff(&value, &next).as_ref(), &at(n)).unwrap();
        value = next;
        // The child must not drop the database it was given.
        std::hint::black_box(&db);
    }
}

#[test]
fn a_killed_apply_leaves_positions_and_rows_agreeing() {
    for db in Db::both("killed") {
        let mut last = 0;
        for run in 0..5 {
            let mut child = Command::new(std::env::current_exe().unwrap())
                .args(["child_applies", "--exact", "--nocapture"])
                .env("NQ_CHILD", &db.location)
                .spawn()
                .unwrap();
            // Until it has applied something, and then at some point.
            let start = Instant::now();
            loop {
                std::thread::sleep(Duration::from_millis(20));
                assert!(child.try_wait().unwrap().is_none(), "the child failed");
                assert!(start.elapsed() < Duration::from_secs(60), "nothing applied");
                let applied = std::panic::catch_unwind(|| db.positions("t"));
                if applied.is_ok_and(|found| found != at(last)) {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(37 * run));
            child.kill().unwrap();
            child.wait().unwrap();
            // A commit that was on its way ends.
            std::thread::sleep(Duration::from_millis(300));

            let Value::Object(found) = db.positions("t") else {
                panic!("positions");
            };
            let Some((_, &Value::Int(n))) = found.iter().next() else {
                panic!("positions");
            };
            assert!(n > last || run == 0, "{n}");
            last = n;
            let kept = db.kept("t");
            assert_eq!(kept.len() as i64, ROWS);
            assert!(kept.values().all(|row| row[1] == Value::Int(n)), "at {n}");
        }
    }
}
