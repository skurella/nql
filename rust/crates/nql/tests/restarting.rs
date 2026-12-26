//! A followed query kept with a state: stopped at any point of a commit and
//! started again, its place ends at what a run gives, and every value the place
//! was at is one a run gave.

#[path = "restarting/faults.rs"]
mod faults;
#[path = "restarting/shop.rs"]
mod shop;

use std::time::{Duration, Instant};

use nql::change::Held;
use nql::package::{Replicated, RowChange, Run, StateStore};
use nql::session::{Error, Keeping, Kept, Prepared};
use nql::types::value::Value;

use faults::{Faults, Memory};
use shop::{commit, shop, Rng};

const SHORT: Duration = Duration::from_millis(2);

fn state(memory: &Memory, faults: &Faults) -> Box<dyn StateStore> {
    let read = memory.clone();
    Box::new(Replicated::new(memory.replica(faults), move || {
        Ok(read.rows())
    }))
}

/// What outlives the process: the place and the state.
#[derive(Default)]
struct World {
    place: Memory,
    state: Memory,
    faults: Faults,
    /// The place holds no positions.
    whole: bool,
}

impl World {
    fn keep(&self, prepared: &Prepared, every: Duration, rebuild: bool) -> Result<Kept, Error> {
        let mut place = self.place.replica(&self.faults);
        place.whole = self.whole;
        let mut keeping = Keeping::new(place);
        keeping.state = Some(state(&self.state, &self.faults));
        (keeping.every, keeping.rebuild) = (every, rebuild);
        prepared.keep(Run::new(), keeping)
    }
}

fn sorted(value: Value) -> Value {
    match value {
        Value::List(mut rows) => {
            rows.sort_by_key(|row| format!("{row:?}"));
            Value::List(rows)
        }
        other => other,
    }
}

/// Steps until the view has taken everything up to `position`. `at` is where
/// the last step that said it was.
fn catch_up(kept: &mut Kept, at: &mut Option<Value>, position: &Value) -> Result<(), Error> {
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        let there = at.as_ref().is_some_and(|at| match at {
            Value::Object(at) => at.iter().any(|(_, at)| at == position),
            _ => false,
        });
        if there {
            return Ok(());
        }
        assert!(Instant::now() < until, "did not catch up to {position:?}");
        if let Some(positions) = kept.next(SHORT)?.positions {
            *at = Some(positions);
        }
    }
}

/// The position of the tables that a place's positions name.
fn position_of(at: &Value) -> i64 {
    let Value::Object(at) = at else {
        panic!("positions: {at:?}");
    };
    let found = at.iter().find(|(name, _)| *name != "#");
    match found {
        Some((_, Value::Int(at))) => *at,
        other => panic!("no position in {other:?}"),
    }
}

const QUERIES: &[&str] = &[
    "orders[total > 20].{id, total}",
    "group(orders, by: {customer}).{customer, n: count(value), total: sum(value.total)}",
    "customers.{me: id, name, spent: sum(orders[customer = me].total)}",
    "{customers: count(customers), orders: count(orders)}",
    "sort(orders, by: {total: desc(total)})[:3]",
    "tags",
    "distinct(orders.customer)",
    // An error that comes and goes: what was given before stands meanwhile.
    "orders[100 / (total - 7) > 3].{id, total}",
];

/// Runs `query` over random commits, killed at random points; `every` of the
/// state's commits.
fn killed(query: &str, seed: u64, every: Duration, whole: bool) -> u32 {
    let (db, session) = shop();
    let prepared = session.prepare(query).expect(query);
    let world = World {
        whole,
        ..World::default()
    };
    let mut rng = Rng(seed * 6151);
    let mut next = 0;
    commit(&db, &mut next, &mut rng);
    let normal = |value: Value| match query == "tags" {
        true => sorted(value),
        false => value,
    };

    // What a run gave after each commit, by the tables' position.
    let mut runs = std::collections::HashMap::new();
    let run = |db: &nql::package::testing::Tables, runs: &mut std::collections::HashMap<_, _>| {
        let Value::Int(at) = db.position() else {
            panic!("a position");
        };
        if let Ok(value) = prepared.run() {
            runs.insert(at, normal(value));
        }
    };
    run(&db, &mut runs);

    let mut kills = 0;
    let mut kept = None;
    let mut at = None;
    let mut checked = 0;
    for round in 0..40 {
        for _ in 0..rng.below(3) {
            commit(&db, &mut next, &mut rng);
            run(&db, &mut runs);
        }
        // Most rounds, the process is going to die somewhere.
        if rng.below(3) > 0 {
            world.faults.after(rng.below(8) as u32);
        }
        let result = (|| {
            if kept.is_none() {
                at = None;
                kept = Some(world.keep(&prepared, every, false)?);
            }
            catch_up(kept.as_mut().expect("opened"), &mut at, &db.position())
        })();
        if let Err(error) = result {
            assert!(
                error.message.contains("killed"),
                "{query}: {}",
                error.message
            );
            kills += 1;
            kept = None;
        }
        world.faults.none();

        let held = world.place.0.lock().unwrap();
        for (value, at) in &held.history[checked..] {
            let expected = &runs[&position_of(at)];
            let value = normal(value.to_value());
            assert_eq!(value, *expected, "{query}, seed {seed}, round {round}");
        }
        checked = held.history.len();
    }

    // A last start, left to finish.
    let mut kept = match kept {
        Some(kept) => kept,
        None => {
            at = None;
            world.keep(&prepared, every, false).expect(query)
        }
    };
    commit(&db, &mut next, &mut rng);
    // Until the result is no error.
    while prepared.run().is_err() {
        commit(&db, &mut next, &mut rng);
    }
    catch_up(&mut kept, &mut at, &db.position()).expect(query);
    kept.finish().expect(query);
    let run = normal(prepared.run().expect(query));
    let place = world.place.0.lock().unwrap().value.clone();
    let place = place.as_ref().map(Held::to_value).expect("a value");
    assert_eq!(normal(place), run, "{query}, seed {seed}: the place");
    kills
}

#[test]
fn killed_at_any_point() {
    let mut kills = 0;
    for query in QUERIES {
        for seed in 1..5 {
            kills += killed(query, seed, Duration::ZERO, false);
        }
    }
    println!("{kills} kills");
    assert!(kills > 100, "too few kills to say anything: {kills}");
}

#[test]
fn killed_with_commits_held_back() {
    for query in QUERIES {
        for seed in 1..3 {
            killed(query, seed, Duration::from_millis(3), false);
        }
    }
}

#[test]
fn another_query_is_refused_and_rebuild_takes_over() {
    let (db, session) = shop();
    let mut rng = Rng(5);
    let mut next = 0;
    commit(&db, &mut next, &mut rng);
    commit(&db, &mut next, &mut rng);
    let world = World::default();
    let prepare = |query: &str| session.prepare(query).expect(query);
    let first = prepare("orders.total");
    let mut kept = world.keep(&first, Duration::ZERO, false).unwrap();
    catch_up(&mut kept, &mut None, &db.position()).unwrap();
    drop(kept);

    let other = prepare("orders[total > 1].total");
    let error = world.keep(&other, Duration::ZERO, false).err().unwrap();
    assert!(
        error.message.contains("the query was `orders.total`"),
        "{}",
        error.message
    );

    let mut kept = world.keep(&other, Duration::ZERO, true).unwrap();
    catch_up(&mut kept, &mut None, &db.position()).unwrap();
    assert_eq!(Value::List(world.place.rows()), other.run().unwrap());
}

/// A source without a log is not read again after a restart: where it holds
/// something else by then, the state is refused.
#[test]
fn a_source_without_a_log_that_changed_is_refused() {
    let (db, mut session) = shop();
    let mut rng = Rng(11);
    let mut next = 0;
    for _ in 0..4 {
        commit(&db, &mut next, &mut rng);
    }
    let value = |n: i64| {
        let ty = nql::types::ty::NqlType::primitive(
            &nql::types::element::PrimitiveType::new("int"),
            false,
        );
        nql::package::Source::value(ty, Value::Int(n))
    };
    session.bind("least", value(10));
    let world = World::default();
    let query = "orders[total > least].{id, total}";
    let before = session.prepare(query).unwrap();
    let mut kept = world.keep(&before, Duration::ZERO, false).unwrap();
    catch_up(&mut kept, &mut None, &db.position()).unwrap();
    drop(kept);

    session.bind("least", value(30));
    let after = session.prepare(query).unwrap();
    let error = world.keep(&after, Duration::ZERO, false).err().unwrap();
    assert!(error.message.contains("contents of the source 'least'"));
    let mut kept = world.keep(&after, Duration::ZERO, true).unwrap();
    catch_up(&mut kept, &mut None, &db.position()).unwrap();
    assert_eq!(Value::List(world.place.rows()), after.run().unwrap());
}

/// With `each_commit`, quick commits are not merged: an order that is new and
/// then cancelled is given as both, with a state or without.
#[test]
fn every_commit_is_given_by_itself() {
    for stateful in [false, true] {
        let db = nql::package::testing::Tables::new();
        let mut session = nql::session::Session::new();
        let fields = ["id", "status"].map(|name| {
            let ty = nql::types::element::PrimitiveType::new("int");
            nql::package::field(name, nql::package::primitive(&ty))
        });
        let row = nql::types::ty::NqlType::structure(fields.to_vec(), false);
        session.bind("orders", db.table("orders", row, &["id"], vec![]));
        let prepared = session.prepare("orders").unwrap();
        let world = World::default();
        let mut keeping = Keeping::new(world.place.replica(&world.faults));
        keeping.state = stateful.then(|| state(&world.state, &world.faults));
        keeping.each_commit = true;
        let mut kept = prepared.keep(Run::new(), keeping).unwrap();
        let mut at = None;
        catch_up(&mut kept, &mut at, &db.position()).unwrap();

        let order = |status| Value::Struct(vec![Value::Int(1), Value::Int(status)]);
        db.commit(vec![("orders", RowChange::Insert(order(0)))]);
        for status in [1, 2, 3] {
            let update = RowChange::Update {
                before: None,
                after: order(status),
                unchanged: Vec::new(),
            };
            db.commit(vec![("orders", update)]);
        }
        catch_up(&mut kept, &mut at, &db.position()).unwrap();
        let history = &world.place.0.lock().unwrap().history;
        let given: Vec<Value> = history.iter().map(|(value, _)| value.to_value()).collect();
        let mut expected = vec![Value::List(Vec::new())];
        expected.extend([0, 1, 2, 3].map(|status| Value::List(vec![order(status)])));
        assert_eq!(given, expected, "with a state: {stateful}");
    }
}

#[test]
fn killed_with_a_place_written_whole() {
    for query in QUERIES {
        for seed in 1..3 {
            killed(query, seed, Duration::ZERO, true);
        }
    }
}

#[test]
fn a_place_somewhere_else_is_refused() {
    let (db, session) = shop();
    let mut rng = Rng(3);
    let mut next = 0;
    commit(&db, &mut next, &mut rng);
    let prepared = session.prepare("orders.total").unwrap();
    let world = World::default();
    let mut kept = world.keep(&prepared, Duration::ZERO, false).unwrap();
    let mut at = None;
    catch_up(&mut kept, &mut at, &db.position()).unwrap();
    // Until the place has been given more than the first value.
    while world.place.0.lock().unwrap().history.len() < 2 {
        commit(&db, &mut next, &mut rng);
        catch_up(&mut kept, &mut at, &db.position()).unwrap();
    }
    drop(kept);

    world.place.0.lock().unwrap().at = None;
    let error = world.keep(&prepared, Duration::ZERO, false).err().unwrap();
    let message = error.message;
    assert!(message.contains("not where the state left it"), "{message}");
    let mut kept = world.keep(&prepared, Duration::ZERO, true).unwrap();
    catch_up(&mut kept, &mut None, &db.position()).unwrap();
    assert_eq!(Value::List(world.place.rows()), prepared.run().unwrap());
}
