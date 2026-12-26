//! A query followed over tables that change: what has been given, applied, is
//! what running the query on the same rows gives.

use std::time::{Duration, Instant};

use nql::change::{apply, Held};
use nql::package::testing::Tables;
use nql::package::{field, primitive, RowChange, Run};
use nql::session::{Following, Moved, Session};
use nql::types::element::PrimitiveType;
use nql::types::ty::NqlType;
use nql::types::value::Value;

const SHORT: Duration = Duration::from_millis(5);

/// A generator that says the same for one seed.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n.max(1) as u64) as usize
    }
}

fn int(n: i64) -> Value {
    Value::Int(n)
}

fn text(text: &str) -> Value {
    Value::Text(text.into())
}

fn row_type(fields: &[(&str, &str)]) -> NqlType {
    let fields = fields
        .iter()
        .map(|(name, ty)| field(name, primitive(&PrimitiveType::new(ty))));
    NqlType::structure(fields.collect(), false)
}

fn customer(id: i64, rng: &mut Rng) -> Value {
    Value::Struct(vec![int(id), text(["ann", "bo", "cy"][rng.below(3)])])
}

fn order(id: i64, rng: &mut Rng) -> Value {
    let customer = int(rng.below(6) as i64);
    Value::Struct(vec![int(id), customer, int(rng.below(50) as i64)])
}

/// A tag has no key: equal rows are told apart by number only.
fn tag(rng: &mut Rng) -> Value {
    Value::Struct(vec![text(["x", "y"][rng.below(2)])])
}

fn shop() -> (Tables, Session) {
    let db = Tables::new();
    let mut session = Session::new();
    let customers = row_type(&[("id", "int"), ("name", "text")]);
    session.bind(
        "customers",
        db.table("customers", customers, &["id"], vec![]),
    );
    let orders = row_type(&[("id", "int"), ("customer", "int"), ("total", "int")]);
    session.bind("orders", db.table("orders", orders, &["id"], vec![]));
    session.bind(
        "tags",
        db.table("tags", row_type(&[("tag", "text")]), &[], vec![]),
    );
    (db, session)
}

/// One transaction of a few random changes.
fn commit(db: &Tables, next: &mut i64, rng: &mut Rng) {
    let mut changes = Vec::new();
    let mut touched = Vec::new();
    for _ in 0..1 + rng.below(3) {
        let table = ["customers", "orders", "tags"][rng.below(3)];
        let rows = db.rows(table);
        let old = (!rows.is_empty()).then(|| rows[rng.below(rows.len())].clone());
        // Each row is touched once, so that the changes hold together.
        let free = old.filter(|row| !touched.contains(&(table, row.clone())));
        *next += 1;
        let fresh = match table {
            "customers" => customer(*next, rng),
            "orders" => order(*next, rng),
            _ => tag(rng),
        };
        let change = match (rng.below(4), free) {
            (0, Some(row)) => {
                touched.push((table, row.clone()));
                RowChange::Delete(row)
            }
            (1, Some(row)) => {
                touched.push((table, row.clone()));
                let mut after = fresh;
                // The key stays.
                if let (Value::Struct(after), Value::Struct(row)) = (&mut after, &row) {
                    if table != "tags" {
                        after[0] = row[0].clone();
                    }
                }
                let before = (table == "tags").then(|| row.clone());
                RowChange::Update {
                    before,
                    after,
                    unchanged: Vec::new(),
                }
            }
            _ => RowChange::Insert(fresh),
        };
        changes.push((table, change));
    }
    db.commit(changes);
}

/// What has been given of a followed query.
#[derive(Default)]
struct Given {
    value: Option<Held>,
    /// The positions of the last step.
    at: Option<Value>,
}

impl Given {
    fn take(&mut self, moved: &Moved) {
        if moved.positions.is_some() {
            self.at = moved.positions.clone();
        }
        if let Some(change) = &moved.change {
            let before = self.value.take().unwrap_or(Held::Value(Value::Null));
            self.value = Some(apply(&before, change).expect("a change that applies"));
        }
    }

    /// Steps until everything up to `position` has been taken.
    fn catch_up(
        &mut self,
        following: &mut Following,
        position: &Value,
        mut each: impl FnMut(&Given),
    ) {
        let until = Instant::now() + Duration::from_secs(20);
        loop {
            assert!(Instant::now() < until, "did not catch up to {position:?}");
            let moved = following.next(SHORT).expect("a step");
            assert!(moved.error.is_none(), "{:?}", moved.error);
            self.take(&moved);
            each(self);
            let at = self.at.as_ref();
            let there = at.is_some_and(|at| match at {
                Value::Object(at) => at.iter().any(|(_, at)| at == position),
                _ => false,
            });
            if there {
                return;
            }
        }
    }

    fn value(&self) -> Value {
        self.value.as_ref().expect("a value").to_value()
    }
}

/// Rows of a table by id, to compare tags, whose order following does not keep.
fn sorted(value: Value) -> Value {
    match value {
        Value::List(mut rows) => {
            rows.sort_by_key(|row| format!("{row:?}"));
            Value::List(rows)
        }
        other => other,
    }
}

#[test]
fn what_is_given_is_what_a_run_gives() {
    let queries = [
        "orders[total > 20].{id, total}",
        "orders.total",
        "count(orders)",
        "sum(orders[total > 10].total)",
        "group(orders, by: {customer}).{customer, n: count(value), total: sum(value.total)}",
        "customers.{me: id, name, spent: sum(orders[customer = me].total)}",
        "{customers: count(customers), orders: count(orders)}",
        "tags",
        "count(tags[tag = \"x\"])",
    ];
    for query in queries {
        for seed in 1..4 {
            let (db, session) = shop();
            let mut rng = Rng(seed * 7919);
            let mut next = 0;
            commit(&db, &mut next, &mut rng);
            let prepared = session.prepare(query).expect(query);
            let mut following = prepared.follow(Run::new()).expect(query);
            let mut given = Given::default();
            for step in 0..30 {
                // Now and then several commits wait for one step.
                for _ in 0..rng.below(4) {
                    commit(&db, &mut next, &mut rng);
                }
                given.catch_up(&mut following, &db.position(), |_| {});
                let run = prepared.run().expect(query);
                let (given, run) = match query.contains("tags") {
                    true => (sorted(given.value()), sorted(run)),
                    false => (given.value(), run),
                };
                assert_eq!(given, run, "{query}, seed {seed}, step {step}");
                let whole = following.value().expect("a value").to_value();
                assert_eq!(sorted(whole), sorted(run), "{query}: value()");
            }
        }
    }
}

#[test]
fn a_commit_is_never_split() {
    let db = Tables::new();
    let mut session = Session::new();
    session.bind(
        "a",
        db.table("a", row_type(&[("id", "int")]), &["id"], vec![]),
    );
    session.bind(
        "b",
        db.table("b", row_type(&[("id", "int")]), &["id"], vec![]),
    );
    let prepared = session.prepare("{a: count(a), b: count(b)}").unwrap();
    let mut following = prepared.follow(Run::new()).unwrap();
    let writer = {
        let db = db.clone();
        std::thread::spawn(move || {
            for id in 0..500 {
                let row = Value::Struct(vec![int(id)]);
                let both = vec![
                    ("a", RowChange::Insert(row.clone())),
                    ("b", RowChange::Insert(row)),
                ];
                db.commit(both);
            }
            db.close();
        })
    };
    let mut given = Given::default();
    loop {
        let moved = following.next(SHORT).unwrap();
        given.take(&moved);
        if let Some(Value::Struct(counts)) = given.value.as_ref().map(Held::to_value) {
            assert_eq!(counts[0], counts[1], "half a commit");
        }
        if moved.ended {
            break;
        }
    }
    writer.join().unwrap();
    assert_eq!(given.value(), Value::Struct(vec![int(500), int(500)]));
}

#[test]
fn a_busy_log_does_not_starve_another() {
    let (busy, quiet) = (Tables::new(), Tables::new());
    let mut session = Session::new();
    session.bind(
        "busy",
        busy.table("t", row_type(&[("n", "int")]), &[], vec![]),
    );
    session.bind(
        "quiet",
        quiet.table("t", row_type(&[("n", "int")]), &[], vec![]),
    );
    let prepared = session
        .prepare("{busy: count(busy), quiet: count(quiet)}")
        .unwrap();
    let mut following = prepared.follow(Run::new()).unwrap();
    let row = || vec![("t", RowChange::Insert(Value::Struct(vec![int(1)])))];
    let mut given = Given::default();
    while given.value.is_none() {
        given.take(&following.next(SHORT).unwrap());
    }

    // A long backlog in one log, then a commit in the other.
    for _ in 0..20_000 {
        busy.commit(row());
    }
    quiet.commit(row());
    loop {
        given.take(&following.next(SHORT).unwrap());
        let Value::Struct(counts) = given.value() else {
            panic!("a struct");
        };
        if counts[1] == int(1) {
            let waited = counts[0].clone();
            assert!(matches!(waited, Value::Int(n) if n < 19_000), "{waited:?}");
            break;
        }
    }
}

#[test]
fn an_error_leaves_what_was_given() {
    let (db, session) = shop();
    let prepared = session.prepare("sum(orders.{x: 100 / total}.x)").unwrap();
    let mut following = prepared.follow(Run::new()).unwrap();
    let row = |id, total| Value::Struct(vec![int(id), int(1), int(total)]);
    db.commit(vec![("orders", RowChange::Insert(row(1, 10)))]);
    let mut given = Given::default();
    given.catch_up(&mut following, &db.position(), |_| {});
    let before = given.value();

    db.commit(vec![("orders", RowChange::Insert(row(2, 0)))]);
    let moved = loop {
        let moved = following.next(SHORT).unwrap();
        if moved.positions.is_some() {
            break moved;
        }
    };
    assert!(moved.error.is_some());
    assert_eq!(moved.change, None);
    db.commit(vec![("orders", RowChange::Delete(row(2, 0)))]);
    given.catch_up(&mut following, &db.position(), |_| {});
    assert_eq!(given.value(), before);
}

#[test]
fn nothing_that_changes_cannot_be_followed() {
    let session = Session::new();
    let prepared = session.prepare("1 + 1").unwrap();
    assert!(!prepared.can_change());
    let error = prepared.follow(Run::new()).err().expect("an error");
    assert!(error.message.contains("nothing"), "{error}");
}

#[test]
fn a_cancelled_run_ends_following() {
    let (_db, session) = shop();
    let prepared = session.prepare("count(orders)").unwrap();
    let run = Run::new();
    let mut following = prepared.follow(run.clone()).unwrap();
    run.cancel();
    assert!(following.next(Duration::from_secs(5)).is_err());
}
