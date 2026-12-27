//! Final rows: over random logs in several partitions, every row that a query
//! gives as final is a row of the query run on the whole log, each once, none
//! missing when the logs end, and what is kept does not grow with the logs.

#[path = "restarting/faults.rs"]
#[allow(dead_code)]
mod faults;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use nql::change::{apply, Change, Held, Key as Id};
use nql::package::prelude::*;
use nql::package::{Commit, Commits, Facts, Feed, Log, Names, Replicated, TableChange, Wanted};
use nql::session::{Following, Keeping, Prepared, Session};
use nql::types::element::PrimitiveType;
use nql::types::time::Timestamp;

use faults::{Faults, Memory};

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n.max(1)
    }
}

/// A row as it arrives.
#[derive(Clone, Copy, Debug)]
struct Sent {
    part: i64,
    id: i64,
    at: i64,
    v: i64,
}

const START: i64 = 1_700_000_040;

fn row(sent: &Sent) -> Value {
    let ts = Timestamp {
        secs: START + sent.at,
        nanos: 0,
    };
    Value::Struct(vec![
        Value::Int(sent.id),
        Value::Timestamp(ts),
        Value::Int(sent.v),
    ])
}

fn row_type() -> NqlType {
    let int = || primitive(&PrimitiveType::new("int"));
    let ts = primitive(&PrimitiveType::new("timestamp"));
    let fields = vec![field("id", int()), field("ts", ts), field("v", int())];
    NqlType::structure(fields, false)
}

#[derive(Clone)]
struct Scripted {
    name: &'static str,
    rows: Arc<Vec<Sent>>,
    partitions: i64,
    chunk: u64,
    /// How far each log is, and which this is: none goes far ahead of another.
    pace: (Arc<[AtomicUsize; 2]>, usize),
}

struct Reading {
    log: Scripted,
    at: usize,
    rng: Rng,
    declared: bool,
}

impl Commits for Reading {
    fn next(&mut self, _wait: Duration) -> Result<Commit> {
        // Slowly enough that steps are small and rows come after others are
        // given.
        std::thread::sleep(Duration::from_micros(200));
        let rows = &self.log.rows;
        let mut changes = Vec::new();
        if !self.declared {
            for part in 0..self.log.partitions {
                let rows = Vec::new();
                changes.push((0, TableChange::Append { part, rows }));
            }
            self.declared = true;
        }
        let count = 1 + self.rng.below(self.log.chunk) as usize;
        let (pace, own) = &self.log.pace;
        let other = pace[1 - own].load(Ordering::Relaxed);
        let ahead = self.at > other.saturating_add(20);
        let until = match ahead {
            true => {
                std::thread::sleep(Duration::from_micros(50));
                self.at
            }
            false => rows.len().min(self.at + count),
        };
        for (offset, sent) in rows.iter().enumerate().take(until).skip(self.at) {
            let append = TableChange::Append {
                part: sent.part,
                rows: vec![(Id::index(offset), row(sent))],
            };
            changes.push((0, append));
        }
        self.at = until;
        let done = self.at == rows.len();
        // A log that has ended holds no other back; nor does one not read.
        let reached = if done { usize::MAX } else { until };
        pace[*own].store(reached, Ordering::Relaxed);
        Ok(Commit {
            changes,
            position: Some(Value::Int(self.at as i64)),
            time: None,
            caught_up: done,
            ended: done,
        })
    }
}

impl Log for Scripted {
    fn open(&self, _: &[Wanted], from: Option<&Value>, _: &Run) -> Result<Box<dyn Commits>> {
        let at = match from {
            Some(Value::Int(at)) => *at as usize,
            _ => 0,
        };
        self.pace.0[self.pace.1].store(at, Ordering::Relaxed);
        Ok(Box::new(Reading {
            log: self.clone(),
            at,
            rng: Rng(self.rows.len() as u64 * 7 + self.chunk),
            declared: false,
        }))
    }

    fn describe(&self) -> String {
        "a script".to_string()
    }
}

impl Reader for Scripted {
    fn read(&self, _: &[nql::package::Key], _: &Request, _: &Run) -> Result<Batches> {
        let batches = (0..self.partitions).map(|part| {
            let of_part = self.rows.iter().filter(|sent| sent.part == part);
            Ok(Batch::of_partition(part, of_part.map(row).collect()))
        });
        Ok(Batches::new(batches.collect::<Vec<_>>().into_iter()))
    }

    fn feed(&self) -> Option<Feed> {
        Some(Feed {
            log: Arc::new(self.clone()),
            table: self.name.to_string(),
            names: Names::Given,
            grows: self.partitions == 1,
            appends: self.partitions > 1,
        })
    }

    fn arrives(&self) -> bool {
        true
    }

    fn describe(&self, _: &Request) -> String {
        "a script".to_string()
    }
}

/// Rows of rising times, some a little out of order and some far back.
fn sent(rng: &mut Rng, partitions: i64, count: i64, ids: u64) -> Vec<Sent> {
    (0..count)
        .map(|id| {
            // Logs of the same count keep the same time, in steps of five
            // seconds, so that times meet bounds exactly.
            let clock = (id * 4 + rng.below(4) as i64) / 5 * 5;
            let at = match rng.below(10) {
                0 => clock - rng.below(24) as i64 * 5,
                1 | 2 => clock - rng.below(3) as i64 * 5,
                _ => clock,
            };
            Sent {
                part: rng.below(partitions as u64) as i64,
                id,
                at,
                v: rng.below(ids) as i64,
            }
        })
        .collect()
}

fn session(logs: &[Scripted], lateness: i64) -> Session {
    let mut session = Session::new();
    for log in logs {
        let mut options = Options::new()
            .with("event_time", "ts")
            .with("lateness", format!("{lateness}s"));
        let facts = Facts::take(&mut options).unwrap();
        let ty = nql::package::list(row_type());
        let source = facts.apply(Source::new(ty, log.clone())).unwrap();
        session.bind(log.name, source);
    }
    // The payments of an order, by a link.
    session
        .relate("orders", "pays", "payments", &[("id", "v")])
        .expect("a link");
    session
}

/// Joins of an order with payments within a time, written in several ways.
const LINKED: &[&str] = &[
    "orders.{id, t: ts, n: count(pays[ts >= t and ts < add_seconds(t, 30)])}",
    "orders.(o => {id: o.id, n: count(pays[ts > add_seconds(o.ts, -20) and ts <= add_seconds(o.ts, 20)])})",
    "orders.{o: id, t: ts, n: count(pays[v = o and ts < add_seconds(t, -60) and ts > add_seconds(t, -200)])}",
    r#"orders.(o => o.{id, ts, paid: sort(pays[v = o.id and ts >= o.ts and ts < add(o.ts, "30 seconds")].id)})"#,
];

#[test]
fn a_join_bounded_in_time_takes_the_bounds_however_it_is_written() {
    let logs = logs(2, 20);
    let (session, whole) = (session(&logs, 15), session(&logs, 15).without_matches());
    // Bounded from above only: the newest payment before the order.
    let newest = "orders.(o => o.{id, last: sort(pays[ts <= o.ts], by: desc(ts))[0].v})";
    let unlinked = QUERIES
        .iter()
        .filter(|q| q.contains("payments[v = o and ts"));
    for query in LINKED.iter().chain(unlinked).chain([&newest]) {
        let plan = session.prepare(query).expect(query).explain();
        assert!(plan.contains(" within "), "{query}\n{plan}");
        // A single run gives what it does without matches.
        let run = |session: &Session| sorted(session.prepare(query).expect(query).run().unwrap());
        assert_eq!(run(&session), run(&whole), "{query}");
    }
}

const QUERIES: &[&str] = &[
    "orders[v > 2].{id, ts}",
    r#"group(orders, by: {h: truncate(ts, "1 minute")}).{h, n: count(value), s: sum(value.v)}"#,
    r#"group(orders, by: {h: truncate(ts, "1 minute"), v}).{h, v, ids: sort(value.id)}"#,
    r#"(group(orders[v != 1], by: {h: truncate(ts, "30 seconds")}).{h, n: count(value)})[n > 2]"#,
    r#"group(flatten(orders.(windows(ts, "1 minute", "20 seconds").{w: it, v: v})), by: {w}).{w, n: count(value), s: sum(value.v)}"#,
    r#"group(orders, by: {h: truncate(ts, "1 minute")}).{h, top: sort(value, by: {v: desc(v), id: id})[:3].id}"#,
    r#"flatten(group(orders, by: {h: truncate(ts, "1 minute")}).{top: sort(value, by: {v: desc(v), id: id})[:3].id}.top)"#,
    "group(orders, by: {ts, v}).{ts, v, n: count(value)}",
    "orders.{o: id, t: ts, paid: sort(payments[v = o and ts >= t and ts < add_seconds(t, 30)].id)}",
    "(orders.{o: id, t: ts, paid: payments[v = o and ts >= t and ts < add_seconds(t, 30)]})[count(paid) = 0].o",
    "orders.{o: id, t: ts, near: count(payments[v = o and ts > add_seconds(t, -20) and ts <= add_seconds(t, 20)])}",
    r#"flatten(group(orders, by: {v}).(sessions(value, at: ts, gap: "20 seconds").{v, start, end, n: count(value), ids: sum(value.id)}))"#,
    r#"(flatten(group(orders, by: {v}).(sessions(value, at: ts, gap: "10 seconds").{start, n: count(value)})))[n > 1]"#,
    // Matches that end before their row, at it, or are cut to a window.
    "orders.{o: id, t: ts, n: count(payments[v = o and ts < t and ts > add_seconds(t, -100)])}",
    r#"group(orders.{o: id, ts, t: ts, m: payments[v = o and ts < add_seconds(t, -60) and ts > add_seconds(t, -200)]}, by: {h: truncate(ts, "1 minute")}).{h, n: count(value)}"#,
    r#"orders.{o: id, t: ts, n: count(payments[v = o and ts >= truncate(t, "minute") and ts <= t])}"#,
    // A log against itself, where rows go before others are done with them.
    "(orders.{o: id, t: ts, n: count(orders[v = o and ts > add_seconds(t, -20) and ts < add_seconds(t, 20)])})[n = 0].o",
    // Two lists of one match, each bounded.
    "orders.{o: id, t: ts, a: count(payments[v = o and ts >= t and ts < add_seconds(t, 5)]), b: count(payments[v = o and ts >= t and ts < add_seconds(t, 40)])}",
    // A session's rows, flattened.
    r#"flatten(group(orders, by: {v}).(sessions(value, at: ts, gap: "10 seconds").value.{id, v}))"#,
    r#"group(orders.{o: id, ts, t: ts, paid: payments[v = o and ts >= t and ts < add_seconds(t, 40)]}, by: {h: truncate(ts, "1 minute")}).{h, unpaid: count(value[count(paid) = 0])}"#,
];

/// The rows, in one order: final rows come as they become final.
fn sorted(value: Value) -> Vec<String> {
    let Value::List(rows) = value else {
        panic!("{value:?} is not rows");
    };
    let mut rows: Vec<String> = rows.iter().map(|row| format!("{row:?}")).collect();
    rows.sort();
    rows
}

/// The rows given until the logs end, the most kept on the way, and how many
/// were given before they ended.
fn followed(mut following: Following) -> (Value, usize, usize) {
    let mut value = Held::Value(Value::Null);
    let (mut most, mut early) = (0, 0);
    loop {
        let moved = following.next(Duration::from_millis(5)).expect("a step");
        assert_eq!(moved.error, None);
        if let Some(change) = moved.change {
            value = apply(&value, &change).unwrap();
        }
        most = most.max(following.kept());
        if moved.ended {
            assert_eq!(following.left_out(), 0);
            break (value.to_value(), most, early);
        }
        early = match &value {
            Held::List(rows) => rows.len(),
            _ => 0,
        };
    }
}

fn logs(seed: u64, count: i64) -> Vec<Scripted> {
    let mut rng = Rng(seed * 2_654_435_761);
    let partitions = 1 + rng.below(3) as i64;
    let chunk = 1 + rng.below(9);
    let orders = sent(&mut rng, partitions, count, 6);
    let payments = sent(&mut rng, partitions, count, count as u64);
    // Some rows come exactly at their partition's watermark, as the lateness
    // of the random tests sets it: the last that are not late.
    let lateness = (seed % 4) as i64 * 15;
    let mut at_the_watermark = |rows: Vec<Sent>| {
        let mut latest = vec![None::<i64>; partitions as usize];
        rows.into_iter()
            .map(|mut row| {
                let latest = &mut latest[row.part as usize];
                if let Some(latest) = latest.filter(|_| rng.below(4) == 0) {
                    row.at = latest - lateness;
                }
                *latest = (*latest).max(Some(row.at));
                row
            })
            .collect::<Vec<_>>()
    };
    let orders = at_the_watermark(orders);
    let payments = at_the_watermark(payments);
    // Payments that pay orders, in their time.
    let payments = payments.iter().map(|p| {
        // One sent about when the payment was, or a little before.
        let order = &orders[(p.id - p.v % 8).max(0) as usize];
        match p.id % 4 {
            0..=2 => Sent { v: order.id, ..*p },
            _ => *p,
        }
    });
    let payments = payments.collect();
    // A log that no query opens is as if it had ended.
    let pace = Arc::new([usize::MAX, usize::MAX].map(AtomicUsize::new));
    [("orders", orders), ("payments", payments)]
        .into_iter()
        .enumerate()
        .map(|(at, (name, rows))| Scripted {
            name,
            rows: Arc::new(rows),
            partitions,
            chunk,
            pace: (pace.clone(), at),
        })
        .collect()
}

#[test]
fn every_row_given_as_final_is_a_row_of_a_run_each_once() {
    let seeds = std::env::var("NQL_FINAL_SEEDS").ok();
    let seeds: u64 = seeds.and_then(|s| s.parse().ok()).unwrap_or(40);
    let only = std::env::var("NQL_FINAL_QUERY").ok();
    let (mut early, mut rows) = (0, 0);
    for seed in 1..seeds {
        let logs = logs(seed, 10 + (seed as i64 * 13) % 90);
        let session = session(&logs, (seed % 4) as i64 * 15);
        for query in QUERIES.iter().chain(LINKED) {
            if only.as_ref().is_some_and(|only| only != query) {
                continue;
            }
            let prepared = session.prepare(query).expect(query);
            let expected = sorted(prepared.run().expect(query));
            let following = prepared.follow_final(Run::new()).expect(query);
            let (given, _, before) = followed(following);
            let given = sorted(given);
            assert_eq!(given, expected, "seed {seed} {query}");
            early += before;
            rows += given.len();
        }
    }
    // Not all of them only at the end.
    println!("{early} of {rows} rows before the end");
    assert!(early > rows / 5 || only.is_some());
}

#[test]
fn what_is_kept_for_final_rows_does_not_grow_with_the_logs() {
    for query in QUERIES.iter().chain(LINKED) {
        let only = std::env::var("NQL_FINAL_QUERY").ok();
        if only.as_ref().is_some_and(|only| only != query) {
            continue;
        }
        let kept = |count: i64| {
            let logs = logs(2, count);
            // Both logs a query joins are waited for from the start.
            if query.contains("pay") {
                for log in &logs {
                    log.pace.0[log.pace.1].store(0, Ordering::Relaxed);
                }
            }
            let session = session(&logs, 15);
            let prepared = session.prepare(query).expect(query);
            let following = prepared.follow_final(Run::new()).expect(query);
            followed(following).1
        };
        let (few, many) = (kept(2000), kept(8000));
        assert!(many <= few * 2 + 20, "{query}: {few} entries, then {many}");
    }
}

/// What the refusal says, and the text it underlines.
fn refused(session: &Session, query: &str) -> (String, String) {
    let prepared = session.prepare(query).expect(query);
    let error = prepared.follow_final(Run::new()).err().expect(query);
    let span = error.span.expect("a place to blame");
    (error.message, query[span.start..span.end].to_string())
}

#[test]
fn a_result_no_row_of_which_is_ever_final_is_refused() {
    let two = logs(3, 20);
    assert!(two[0].partitions > 1, "several partitions");
    let session = session(&two, 0);
    let cases = [
        (
            "group(orders, by: {h: hour(ts)}).{h, n: count(value)}",
            "hour(ts) comes again",
            "hour(ts)",
        ),
        (
            "group(orders, by: {v}).{v, n: count(value)}",
            "a group by this never closes",
            "{v}",
        ),
        (
            r#"group(orders, by: {v}).{v, s: sessions(value, at: ts, gap: "20 seconds")}"#,
            "flatten the sessions",
            "sessions",
        ),
        (
            "orders.{o: id, all: orders.id}",
            "apart from the rows",
            "orders",
        ),
        (
            "orders.{o: id, t: ts, all: payments[v = o], near: all[ts < add_seconds(t, 5)]}.{o, n: count(all), m: count(near)}",
            "never closes",
            "payments[v = o]",
        ),
        (
            r#"group(flatten(orders.{o: v, t: ts, m: orders[id = o and ts <= t and ts > add_seconds(t, -100)]}.m), by: {h: truncate(ts, "10 seconds")}).{h, n: count(value)}"#,
            "never closes",
            "{h: truncate",
        ),
        (
            r#"flatten(group(flatten(group(orders, by: {v}).(sessions(value, at: ts, gap: "5 seconds").{v, start, end})), by: {v}).(sessions(value, at: end, gap: "15 seconds").{v, start}))"#,
            "groups of groups",
            "group",
        ),
        (
            r#"flatten(group(orders, by: {v}).(sessions(value, at: ts, gap: "5 seconds").{v, start, end})).{o: v, t: start, near: orders[id = o and ts < add_seconds(t, 60)].id}"#,
            "apart from the rows",
            "orders",
        ),
        ("count(orders)", "one value", "count(orders)"),
        (
            "group(orders, by: {v}).(value[0])",
            "a group by this never closes",
            "{v}",
        ),
        (
            "(orders.{o: id, t: ts, paid: payments[v = o and ts >= t]}).{o, n: count(paid)}",
            "the list of 'payments' rows never closes",
            "payments[v = o and ts >= t]",
        ),
        (
            r#"group(orders, by: {m: truncate(ts, "1 minute")}).{m, all: count(orders)}"#,
            "one value over all rows",
            "count(orders)",
        ),
    ];
    for (query, says, blames) in cases {
        let (message, blamed) = refused(&session, query);
        assert!(message.contains(says), "{query}: {message}");
        assert!(
            blamed.contains(blames) || blames.contains(&blamed),
            "{query}: {blamed:?}"
        );
    }
}

#[test]
fn the_first_of_rows_that_come_in_order_is_final_at_once() {
    let mut one = logs(5, 30);
    for log in &mut one {
        log.partitions = 1;
        let rows = log.rows.iter().map(|sent| Sent { part: 0, ..*sent });
        log.rows = Arc::new(rows.collect());
    }
    let session = session(&one, 0);
    let query = "group(orders, by: {v}).(value[0])";
    let prepared = session.prepare(query).unwrap();
    let following = prepared.follow_final(Run::new()).unwrap();
    let (given, ..) = followed(following);
    assert_eq!(sorted(given), sorted(prepared.run().unwrap()));
}

/// The rows of the place after following with a state, stopped after every
/// step it saves and started again, and how often that was.
fn restarted(prepared: &Prepared, query: &str) -> (Value, usize) {
    let (place, state, faults) = (Memory::default(), Memory::default(), Faults::default());
    for starts in 1.. {
        assert!(starts < 2000, "{query}: it does not end");
        let read = state.clone();
        let store = Replicated::new(state.replica(&faults), move || Ok(read.rows()));
        let mut keeping = Keeping::new(place.replica(&faults));
        keeping.state = Some(Box::new(store));
        keeping.final_rows = true;
        let mut kept = prepared.keep(Run::new(), keeping).expect(query);
        loop {
            let moved = kept.next(Duration::from_millis(5)).expect(query);
            assert_eq!(moved.error, None, "{query}");
            if moved.ended {
                kept.finish().expect(query);
                return (Value::List(place.rows()), starts);
            }
            // A step was made, and saved: the next one is another process's.
            if moved.positions.is_some() {
                break;
            }
        }
    }
    unreachable!()
}

#[test]
fn final_rows_saved_and_loaded_at_every_step_are_each_given_once() {
    let mut all = 0;
    for seed in 1..10 {
        let logs = logs(seed, 10 + (seed as i64 * 13) % 90);
        let session = session(&logs, (seed % 4) as i64 * 15);
        for query in QUERIES {
            let prepared = session.prepare(query).expect(query);
            let expected = sorted(prepared.run().expect(query));
            let (given, starts) = restarted(&prepared, query);
            assert_eq!(sorted(given), expected, "seed {seed} {query}");
            all += starts;
        }
    }
    println!("{all} starts");
    assert!(all > 500);
}

#[test]
fn an_open_window_keeps_totals_and_no_rows() {
    let query = r#"group(orders, by: {h: truncate(ts, "1 hour")}).{h, n: count(value), s: sum(value.v), top: max(value.v)}"#;
    let kept = |count: i64| {
        let mut logs = logs(4, count);
        for log in &mut logs {
            // All within one hour.
            let rows = log.rows.iter().map(|sent| Sent {
                at: sent.at % 1000,
                ..*sent
            });
            log.rows = Arc::new(rows.collect());
        }
        let session = session(&logs, 2000);
        let prepared = session.prepare(query).unwrap();
        let following = prepared.follow_final(Run::new()).unwrap();
        let (given, most, _) = followed(following);
        assert_eq!(sorted(given), sorted(prepared.run().unwrap()));
        most
    };
    let (few, many) = (kept(100), kept(3000));
    assert!(many < 40, "{few} entries, then {many}");
}

#[test]
fn a_final_row_that_is_an_error_is_left_out_and_following_goes_on() {
    let logs = logs(6, 200);
    let session = session(&logs, 15);
    // Windows with a row of `v` 0 divide by it.
    let query =
        r#"group(orders, by: {h: truncate(ts, "10 seconds")}).{h, s: sum(value.(10 // v))}"#;
    let prepared = session.prepare(query).unwrap();
    let whole = prepared.run().expect_err("an error somewhere");
    let mut following = prepared.follow_final(Run::new()).unwrap();
    let (mut given, mut left) = (0, 0);
    loop {
        let moved = following.next(Duration::from_millis(5)).expect("a step");
        assert_eq!(moved.error, None, "{whole:?}");
        given += match moved.change {
            Some(Change::Set(Held::List(rows))) => rows.len(),
            Some(Change::List(list)) => list.entries().len(),
            Some(other) => panic!("final rows only come: {other:?}"),
            None => 0,
        };
        left += moved.left_out.len();
        if moved.ended {
            break;
        }
    }
    // The same windows, counted where no row can be an error.
    let windows =
        r#"group(orders, by: {h: truncate(ts, "10 seconds")}).{h, zero: any(value.v = 0)}"#;
    let Value::List(rows) = session.prepare(windows).unwrap().run().unwrap() else {
        panic!("rows");
    };
    let zero = |row: &Value| matches!(row, Value::Struct(f) if f[1] == Value::Bool(true));
    let zeros = rows.iter().filter(|row| zero(row)).count();
    assert!(zeros > 0);
    assert_eq!((given, left), (rows.len() - zeros, zeros));
}

/// A predicate over a group is an error while the group has one row: an error
/// only once that is so for good, and then of its row alone.
#[test]
fn an_error_that_a_later_row_takes_away_is_not_given() {
    let mut one = logs(5, 40);
    for log in &mut one {
        log.partitions = 1;
        // Two rows a window.
        let rows = log.rows.iter().map(|sent| Sent {
            part: 0,
            at: sent.id / 2 * 20 + sent.id % 2,
            ..*sent
        });
        log.rows = Arc::new(rows.collect());
    }
    let session = session(&one, 0);
    let query = r#"(group(orders, by: {h: truncate(ts, "20 seconds")}).{h, n: count(value)})[10 // (n - 1) > 0].n"#;
    let prepared = session.prepare(query).unwrap();
    let following = prepared.follow_final(Run::new()).unwrap();
    let (given, ..) = followed(following);
    assert_eq!(sorted(given), sorted(prepared.run().unwrap()));
}

/// Joined to a table that never changes, a log keeps nothing for a row once it
/// is given.
#[test]
fn a_table_that_never_changes_keeps_no_row_of_a_log() {
    let kept = |count: i64| {
        let logs = logs(2, count);
        let mut session = session(&logs, 15);
        let rows = (0..6).map(|id| {
            row(&Sent {
                part: 0,
                id,
                at: 0,
                v: id,
            })
        });
        let ty = nql::package::list(row_type());
        session.bind("names", Source::value(ty, Value::List(rows.collect())));
        let query = r#"group(orders.{o: v, ts, m: names[id = o].v}, by: {h: truncate(ts, "20 seconds")}).{h, n: sum(value.(count(m)))}"#;
        let prepared = session.prepare(query).unwrap();
        followed(prepared.follow_final(Run::new()).unwrap()).1
    };
    let (few, many) = (kept(400), kept(4000));
    assert!(many <= few * 2 + 20, "{few} entries, then {many}");
}
