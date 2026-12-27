//! A run that ends part way: a log fails, the run is cancelled, a step is
//! refused, the process is killed, the result is an error. A position is saved
//! only for what a step took, and a restart ends at what a run gives.

#[path = "restarting/faults.rs"]
mod faults;
#[path = "restarting/script.rs"]
mod script;
#[path = "restarting/shop.rs"]
#[allow(dead_code)]
mod shop;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use nql::change::Held;
use nql::maintain::{Entry, Stored};
use nql::package::{Replicated, Result, Rewritten, RowChange, Run, StateStore, Writer, Written};
use nql::session::{Keeping, Kept, Prepared};
use nql::types::ty::NqlType;
use nql::types::value::Value;

use faults::{Faults, Memory};
use script::{row, session, Event, Script};
use shop::Rng;

const SHORT: Duration = Duration::from_millis(5);
/// No commit is due while a test runs.
const LATER: Duration = Duration::from_secs(3600);
const COUNTED: &str = "a.(x => x.{id, total, n: count(b[id = x.id])})";

/// What outlives the process.
#[derive(Default)]
struct World {
    place: Memory,
    state: Memory,
    faults: Faults,
}

impl World {
    fn state(&self) -> Box<dyn StateStore> {
        let read = self.state.clone();
        let replica = self.state.replica(&self.faults);
        Box::new(Replicated::new(replica, move || Ok(read.rows())))
    }

    fn keeping(&self, every: Duration) -> Keeping {
        let mut keeping = Keeping::new(self.place.replica(&self.faults));
        keeping.state = Some(self.state());
        keeping.every = every;
        keeping
    }

    fn keep(&self, prepared: &Prepared, every: Duration) -> Kept {
        let kept = prepared.keep(Run::new(), self.keeping(every));
        kept.map_err(|e| e.message).unwrap()
    }

    fn place(&self) -> Value {
        sorted(Value::List(self.place.rows()))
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

fn steps(kept: &mut Kept, count: usize) -> std::result::Result<(), String> {
    for _ in 0..count {
        kept.next(SHORT).map_err(|e| e.message)?;
    }
    Ok(())
}

/// As `nq` does: steps until an error, then `finish`. The error.
fn until_error(mut kept: Kept) -> String {
    for _ in 0..2000 {
        if let Err(error) = kept.next(SHORT) {
            kept.finish().map_err(|e| e.message).unwrap();
            return error.message;
        }
    }
    panic!("no error");
}

/// Waits for the logs' threads to have read what was said.
fn read_by_now() {
    std::thread::sleep(Duration::from_millis(50));
}

/// Starts again, adds a row, and compares the place with a run.
fn goes_on(world: &World, prepared: &Prepared, a: &Script) {
    let mut kept = world.keep(prepared, Duration::ZERO);
    steps(&mut kept, 30).unwrap();
    a.insert(1000, 30);
    steps(&mut kept, 30).unwrap();
    assert_eq!(world.place(), sorted(prepared.run().unwrap()));
}

#[test]
fn a_log_that_fails_keeps_what_came_before() {
    for failing in ["the same log", "another log"] {
        let (a, b) = (Script::default(), Script::default());
        a.insert(1, 10);
        b.insert(1, 10);
        let session = session(&a, &b);
        let prepared = session.prepare(COUNTED).unwrap();
        let world = World::default();
        let mut kept = world.keep(&prepared, LATER);
        steps(&mut kept, 30).unwrap();

        a.insert(2, 20);
        read_by_now();
        match failing {
            "the same log" => a.say(Event::Fail),
            _ => b.say(Event::Fail),
        }
        read_by_now();
        assert_eq!(until_error(kept), "lost", "{failing}");

        a.repair();
        b.repair();
        goes_on(&world, &prepared, &a);
    }
}

#[test]
fn a_cancelled_run_saves_no_position_past_its_steps() {
    let (a, b) = (Script::default(), Script::default());
    a.insert(1, 10);
    let session = session(&a, &b);
    let prepared = session.prepare("a[total > 5]").unwrap();
    let world = World::default();
    for round in 0..20 {
        let run = Run::new();
        let kept = prepared.keep(run.clone(), world.keeping(LATER));
        let mut kept = kept.map_err(|e| e.message).unwrap();
        steps(&mut kept, 5).unwrap();
        for index in 0..40 {
            a.insert(2 + round * 100 + index, 20);
        }
        a.say(Event::Cancel);
        assert_eq!(until_error(kept), "cancelled");
        a.repair();
    }
    goes_on(&world, &prepared, &a);
}

#[test]
fn a_step_that_is_refused_saves_nothing_of_itself() {
    let (a, b) = (Script::default(), Script::default());
    a.insert(1, 10);
    b.insert(1, 10);
    let session = session(&a, &b);
    let prepared = session.prepare(COUNTED).unwrap();
    let world = World::default();
    let mut kept = world.keep(&prepared, LATER);
    steps(&mut kept, 30).unwrap();
    a.insert(2, 20);
    b.delete_what_is_not_there();
    read_by_now();
    let refused = until_error(kept);

    // The change is read again, and refused again, until it is gone.
    let kept = world.keep(&prepared, Duration::ZERO);
    assert_eq!(until_error(kept), refused);
    b.repair();
    goes_on(&world, &prepared, &a);
}

/// A run that writes a file, which after it is whole or not changed.
struct File(Arc<Mutex<Vec<Value>>>, Vec<Value>);

impl Writer for File {
    fn begin(&mut self, _: &NqlType) -> Result<()> {
        Ok(())
    }

    fn write(&mut self, rows: Vec<Value>) -> Result<()> {
        self.1.extend(rows);
        Ok(())
    }

    fn finish(&mut self) -> Result<Written> {
        *self.0.lock().unwrap() = std::mem::take(&mut self.1);
        Ok(Written { rows: 0, to: None })
    }

    fn abort(&mut self) {}
}

#[test]
fn a_whole_file_waits_out_an_error_after_a_restart() {
    let (a, b) = (Script::default(), Script::default());
    a.insert(1, 10);
    let session = session(&a, &b);
    let prepared = session.prepare("a.{id, x: 100 / total}").unwrap();
    let world = World::default();
    let file = Arc::new(Mutex::new(Vec::new()));
    let keep = |every| {
        let file = file.clone();
        let create = move || Ok(Box::new(File(file.clone(), Vec::new())) as Box<dyn Writer>);
        let mut keeping = Keeping::new(Box::new(Rewritten::new(create, Duration::ZERO)));
        keeping.state = Some(world.state());
        keeping.every = every;
        let kept = prepared.keep(Run::new(), keeping);
        kept.map_err(|e| e.message).unwrap()
    };
    let mut kept = keep(Duration::ZERO);
    steps(&mut kept, 30).unwrap();
    kept.finish().unwrap();

    // A good change and then an error, both before the next commit is due.
    let mut kept = keep(Duration::from_millis(300));
    a.insert(2, 20);
    steps(&mut kept, 10).unwrap();
    a.insert(3, 0);
    steps(&mut kept, 100).unwrap();
    a.say(Event::Rows(vec![RowChange::Delete(row(3, 0))]));
    steps(&mut kept, 100).unwrap();
    let written = Value::List(file.lock().unwrap().clone());
    assert_eq!(sorted(written), sorted(prepared.run().unwrap()));
}

/// A state that starts over a place that holds a value: with `--rebuild`, or a
/// first one where there was none. Killed at each point, it goes on.
#[test]
fn a_new_state_over_an_old_place_can_be_killed() {
    let (a, b) = (Script::default(), Script::default());
    a.insert(1, 10);
    let session = session(&a, &b);
    let prepared = session.prepare("a.total").unwrap();
    for rebuild in [true, false] {
        for point in 0..12 {
            let world = World::default();
            let mut before = world.keeping(Duration::ZERO);
            if !rebuild {
                before.state = None;
            }
            let kept = prepared.keep(Run::new(), before);
            let mut kept = kept.map_err(|e| e.message).unwrap();
            steps(&mut kept, 30).unwrap();
            kept.finish().unwrap();

            world.faults.after(point);
            let mut keeping = world.keeping(Duration::ZERO);
            keeping.rebuild = rebuild;
            if let Ok(mut kept) = prepared.keep(Run::new(), keeping) {
                let _ = steps(&mut kept, 30);
            }
            world.faults.none();
            let again = prepared.keep(Run::new(), world.keeping(Duration::ZERO));
            let error = again.err().map(|e| e.message);
            assert_eq!(error, None, "rebuild {rebuild}, killed at {point}");
        }
    }
}

const QUERIES: &[&str] = &[
    COUNTED,
    "group(a, by: {k: total % 5}).{k, n: count(value), s: sum(value.total), m: max(value.id)}",
    "a[total > 20].{id, total}",
    "{n: count(a), m: count(b), x: 100 / (count(a) % 4)}",
    "sort(a, by: {total: desc(total), id})[:5]",
    "distinct(a.total)",
    "union_all(a.total, b.total)",
    "group(a, by: {k: total % 5}).{k, x: 100 / (count(value) % 3), ids: value.id}",
    "max(a.total) ?? 0",
];

/// A few commits to each log.
fn change(logs: [&Script; 2], rng: &mut Rng, next: &mut i64) {
    for log in logs {
        for _ in 0..rng.below(3) {
            let there = log.rows();
            let mut changes = Vec::new();
            let mut touched = Vec::new();
            for _ in 0..1 + rng.below(3) {
                let old = (!there.is_empty() && !log.grows)
                    .then(|| there[rng.below(there.len())].clone())
                    .filter(|row| !touched.contains(row));
                let total = rng.below(40) as i64;
                match (rng.below(4), old) {
                    (0, Some(old)) => {
                        touched.push(old.clone());
                        changes.push(RowChange::Delete(old));
                    }
                    (1, Some(old)) => {
                        touched.push(old.clone());
                        let Value::Struct(fields) = &old else {
                            panic!("not a row");
                        };
                        let after = Value::Struct(vec![fields[0].clone(), Value::Int(total)]);
                        changes.push(RowChange::Update {
                            before: None,
                            after,
                            unchanged: Vec::new(),
                        });
                    }
                    _ => {
                        *next += 1;
                        changes.push(RowChange::Insert(row(*next, total)));
                    }
                }
            }
            log.say(Event::Rows(changes));
        }
    }
}

/// Runs that are killed, cancelled, and lose a log, one after another; then
/// one to the end.
fn all_at_once(query: &str, grows: bool, seed: u64) {
    let [a, b] = [(); 2].map(|()| Script::new(grows));
    let session = session(&a, &b);
    let prepared = session.prepare(query).unwrap();
    let mut rng = Rng(seed * 7919 + u64::from(grows) + 1);
    let world = World::default();
    let whole = rng.below(3) == 0;
    let keep = |every, run: Run| {
        let mut place = world.place.replica(&world.faults);
        place.whole = whole;
        let mut keeping = Keeping::new(place);
        keeping.state = Some(world.state());
        keeping.every = every;
        prepared.keep(run, keeping).map_err(|e| e.message)
    };
    let mut next = 0;
    let context = format!("{query}, grows {grows}, seed {seed}, whole {whole}");

    for _ in 0..15 {
        let every = [Duration::ZERO, Duration::from_millis(4), LATER][rng.below(3)];
        if rng.below(2) == 0 {
            world.faults.after(rng.below(20) as u32);
        }
        let run = Run::new();
        let ran = (|| {
            let mut kept = keep(every, run.clone())?;
            let mut failed = Ok(());
            for _ in 0..rng.below(6) {
                change([&a, &b], &mut rng, &mut next);
                if rng.below(2) == 0 {
                    std::thread::sleep(Duration::from_millis(3));
                }
                if rng.below(12) == 0 {
                    [&a, &b][rng.below(2)].say(Event::Fail);
                }
                if rng.below(12) == 0 {
                    run.cancel();
                }
                failed = failed.and_then(|()| steps(&mut kept, rng.below(4)));
            }
            // Or the process goes without finishing.
            if rng.below(3) > 0 {
                kept.finish().map_err(|e| e.message)?;
            }
            failed
        })();
        world.faults.none();
        a.repair();
        b.repair();
        if let Err(error) = ran {
            let expected = ["killed", "lost", "cancelled"];
            let expected = expected.iter().any(|word| error.contains(word));
            assert!(expected, "{context}: {error}");
        }
    }

    // To the end, once the result is no error.
    let mut kept = keep(Duration::ZERO, Run::new()).unwrap();
    let mut tries = 0;
    while prepared.run().is_err() {
        tries += 1;
        if tries == 100 {
            return;
        }
        change([&a, &b], &mut rng, &mut next);
    }
    let right = prepared.run().unwrap();
    steps(&mut kept, 40).unwrap();
    kept.finish().map_err(|e| e.message).unwrap();
    let place = world.place.0.lock().unwrap();
    let place = place.value.as_ref().map(Held::to_value);
    let ordered = query.starts_with("sort");
    let order = |value: Value| match ordered {
        true => value,
        false => sorted(value),
    };
    assert_eq!(place.map(order), Some(order(right)), "{context}");
}

/// `SEEDS` and `FROM` widen the run.
#[test]
fn killed_cancelled_and_failing_runs_end_at_what_a_run_gives() {
    let read = |name: &str, or: u64| std::env::var(name).map_or(or, |s| s.parse().unwrap());
    let (from, seeds) = (read("FROM", 1), read("SEEDS", 2));
    for query in QUERIES {
        for grows in [false, true] {
            for seed in from..from + seeds {
                all_at_once(query, grows, seed);
            }
        }
    }
}

/// A state that counts what is written of the change that waits.
struct Counted(Box<dyn StateStore>, Arc<Mutex<usize>>);

impl StateStore for Counted {
    fn load(&mut self) -> Result<Vec<Stored>> {
        self.0.load()
    }

    fn commit(&mut self, changes: Vec<Entry>) -> Result<()> {
        let pending = changes.iter().filter(|e| e.node == "result.pending");
        let bytes: usize = pending.filter_map(|e| e.value.as_ref()).map(Vec::len).sum();
        *self.1.lock().unwrap() += bytes;
        self.0.commit(changes)
    }
}

#[test]
fn the_change_that_waits_for_an_error_is_not_written_whole_each_time() {
    let (a, b) = (Script::default(), Script::default());
    a.insert(0, 0);
    let session = session(&a, &b);
    let prepared = session.prepare("a.{id, x: 100 / total}").unwrap();
    let world = World::default();
    let written = Arc::new(Mutex::new(0));
    let keep = || {
        let mut keeping = world.keeping(Duration::ZERO);
        keeping.state = Some(Box::new(Counted(world.state(), written.clone())));
        let kept = prepared.keep(Run::new(), keeping);
        kept.map_err(|e| e.message).unwrap()
    };
    let mut kept = keep();
    steps(&mut kept, 10).unwrap();
    for id in 1..4000 {
        a.insert(id, 5);
        if id % 20 == 0 {
            steps(&mut kept, 4).unwrap();
        }
    }
    steps(&mut kept, 100).unwrap();
    drop(kept);
    // Some 200 commits of 4000 rows that wait: each row a few times at most.
    let bytes = *written.lock().unwrap();
    assert!(bytes < 4000 * 200, "{bytes} bytes");

    // Started again, it puts the pieces together.
    let mut kept = keep();
    a.say(Event::Rows(vec![RowChange::Delete(row(0, 0))]));
    steps(&mut kept, 50).unwrap();
    assert_eq!(world.place(), sorted(prepared.run().unwrap()));
}

/// A file that is written anew has no position while it is being written.
#[test]
fn a_place_cut_short_while_it_was_set_whole_is_set_again() {
    let (a, b) = (Script::default(), Script::default());
    a.insert(1, 10);
    let session = session(&a, &b);
    let prepared = session.prepare("a.total").unwrap();
    // Started over, and killed before or after the state is written.
    for point in 0..6 {
        let world = World::default();
        let mut kept = world.keep(&prepared, Duration::ZERO);
        steps(&mut kept, 30).unwrap();
        drop(kept);
        world.faults.after(point);
        let mut keeping = world.keeping(Duration::ZERO);
        keeping.rebuild = true;
        if let Ok(mut kept) = prepared.keep(Run::new(), keeping) {
            let _ = steps(&mut kept, 30);
        }
        world.faults.none();
        {
            let mut place = world.place.0.lock().unwrap();
            (place.value, place.at) = (None, None);
        }
        let again = prepared.keep(Run::new(), world.keeping(Duration::ZERO));
        let mut kept = again.map_err(|e| e.message).unwrap();
        steps(&mut kept, 30).unwrap();
        assert_eq!(world.place(), sorted(prepared.run().unwrap()), "{point}");
    }
}
