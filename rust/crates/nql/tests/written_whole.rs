//! A place that holds no positions, as a file that is written whole: the state
//! keeps the result beside the view, and the view no more than it needs.

#[path = "restarting/faults.rs"]
#[allow(dead_code)]
mod faults;
#[path = "restarting/script.rs"]
#[allow(dead_code)]
mod script;

use std::time::{Duration, Instant};

use nql::change::Held;
use nql::package::{Replicated, RowChange, Run, StateStore};
use nql::session::{Keeping, Kept, Prepared};
use nql::types::value::Value;

use faults::{Faults, Memory};
use script::{row, session, Event, Script};

const SHORT: Duration = Duration::from_millis(2);

#[derive(Default)]
struct World {
    place: Memory,
    state: Memory,
}

impl World {
    fn keep(&self, prepared: &Prepared) -> Kept {
        let faults = Faults::default();
        let mut place = self.place.replica(&faults);
        place.whole = true;
        let mut keeping = Keeping::new(place);
        let read = self.state.clone();
        let replica = self.state.replica(&faults);
        let state = Replicated::new(replica, move || Ok(read.rows()));
        keeping.state = Some(Box::new(state) as Box<dyn StateStore>);
        keeping.every = Duration::ZERO;
        let kept = prepared.keep(Run::new(), keeping);
        kept.map_err(|e| e.message).unwrap()
    }

    fn place(&self) -> Option<Value> {
        let held = self.place.0.lock().unwrap();
        held.value.as_ref().map(Held::to_value)
    }
}

/// Steps until all there is has been read.
fn steps(kept: &mut Kept) {
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut settled = 0;
    while settled < 3 {
        let moved = kept.next(SHORT).map_err(|e| e.message).unwrap();
        settled = match moved.caught_up {
            true => settled + 1,
            false => 0,
        };
        assert!(Instant::now() < deadline, "never caught up");
    }
}

fn update(id: i64, total: i64) -> Event {
    Event::Rows(vec![RowChange::Update {
        before: None,
        after: row(id, total),
        unchanged: Vec::new(),
    }])
}

/// The place ends at what a run gives, after each restart too, finished or
/// killed; how many entries the state has at the end.
fn kept_over_restarts(query: &str, grows: bool) -> usize {
    let (a, b) = (Script::new(grows), Script::new(grows));
    for id in 0..2000 {
        a.insert(id, id % 7);
    }
    let session = session(&a, &b);
    let prepared = session.prepare(query).unwrap();
    let world = World::default();
    let right = |context: &str| {
        let ran = prepared.run().unwrap();
        assert_eq!(world.place(), Some(ran), "{query}, {context}");
    };
    let mut kept = world.keep(&prepared);
    steps(&mut kept);
    right("at first");
    for (round, finished) in [false, true, false].into_iter().enumerate() {
        let id = 100 * round as i64 + 3;
        match grows {
            true => a.insert(3000 + id, 100 + id),
            false => {
                a.say(update(id, 100 + id));
                let gone = row(id + 1, (id + 1) % 7);
                a.say(Event::Rows(vec![RowChange::Delete(gone)]));
            }
        }
        steps(&mut kept);
        right("before a restart");
        match finished {
            true => drop(kept.finish().map_err(|e| e.message).unwrap()),
            false => drop(kept),
        }
        // Killed before the file was written: all there is of it is the state.
        world.place.0.lock().unwrap().value = None;
        a.insert(5000 + round as i64, 1);
        kept = world.keep(&prepared);
        steps(&mut kept);
        right("after it");
    }
    world.state.rows().len()
}

const AGGREGATES: [&str; 3] = [
    "group(a, by: {k: total % 3}).{k, n: count(value), s: sum(value.total)}",
    "{n: count(a), s: sum(a.total)}",
    "count(a)",
];

#[test]
fn an_aggregate_of_rows_that_only_come_keeps_by_its_groups() {
    for query in AGGREGATES {
        let entries = kept_over_restarts(query, true);
        assert!(entries < 60, "{query}: {entries} entries for 2000 rows");
    }
}

#[test]
fn nested_moving_and_plain_results_come_back() {
    let moving = [
        "group(a, by: {k: total % 3}).{k, ids: value.id}",
        "sort(a, by: {total, id})",
        "group(sort(a, by: {total: desc(total), id}), by: {k: total % 2}).{k, top: value[:3].id}",
        "{n: count(a), top: max(a.total), low: a[total > 50].id}",
        "a.total",
        "max(a.total) ?? 0",
        "a[total > 1000].id",
    ];
    for query in moving.into_iter().chain(AGGREGATES) {
        kept_over_restarts(query, false);
    }
}
