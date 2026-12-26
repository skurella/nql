//! Facts across restarts, and of a source a query reads twice: what is quiet,
//! late, a copy or set aside.

#[path = "restarting/faults.rs"]
#[allow(dead_code)]
mod faults;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use faults::{Faults, Memory};
use nql::change::Key as Id;
use nql::package::prelude::*;
use nql::package::{Commit, Commits, Facts, Feed, Log, Names, Replicated, TableChange, Wanted};
use nql::session::{Keeping, Session};
use nql::types::element::PrimitiveType;
use nql::types::time::Timestamp;

const START: i64 = 1_700_000_000;

fn time(at: i64) -> Timestamp {
    Timestamp {
        secs: START + at,
        nanos: 0,
    }
}

/// (partition, id, seconds)
type Sent = (i64, i64, i64);

fn row(sent: &Sent) -> Value {
    Value::Struct(vec![Value::Int(sent.1), Value::Timestamp(time(sent.2))])
}

fn row_type() -> NqlType {
    let of = |name: &str| primitive(&PrimitiveType::new(name));
    let fields = vec![field("id", of("int")), field("ts", of("timestamp"))];
    NqlType::structure(fields, false)
}

/// Commits as they are written: rows, and whether that was all there was.
#[derive(Clone)]
struct Script {
    commits: Arc<Vec<(Vec<Sent>, bool)>>,
    partitions: i64,
}

struct Reading {
    log: Script,
    at: usize,
    declared: bool,
}

impl Commits for Reading {
    fn next(&mut self, _wait: Duration) -> Result<Commit> {
        let mut changes = Vec::new();
        if !self.declared {
            let partitions = 0..self.log.partitions;
            changes.extend(partitions.map(|part| (0, TableChange::Append { part, rows: vec![] })));
            self.declared = true;
        }
        let mut caught_up = true;
        if let Some((rows, all)) = self.log.commits.get(self.at) {
            for (n, sent) in rows.iter().enumerate() {
                let id = Id::tuple(&[
                    Id::of_value(&Value::Int(sent.0)),
                    Id::of_value(&Value::Int((self.at * 1000 + n) as i64)),
                ]);
                let append = TableChange::Append {
                    part: sent.0,
                    rows: vec![(id, row(sent))],
                };
                changes.push((0, append));
            }
            caught_up = *all;
            self.at += 1;
        }
        Ok(Commit {
            changes,
            position: Some(Value::Int(self.at as i64)),
            time: None,
            caught_up,
            ended: self.at >= self.log.commits.len(),
        })
    }
}

impl Log for Script {
    fn open(&self, _: &[Wanted], from: Option<&Value>, _: &Run) -> Result<Box<dyn Commits>> {
        let at = match from {
            Some(Value::Int(at)) => *at as usize,
            _ => 0,
        };
        Ok(Box::new(Reading {
            log: self.clone(),
            at,
            declared: false,
        }))
    }

    fn describe(&self) -> String {
        "a script".to_string()
    }
}

impl Reader for Script {
    fn read(&self, _: &[nql::package::Key], _: &Request, _: &Run) -> Result<Batches> {
        let rows: Vec<Sent> = self.commits.iter().flat_map(|c| c.0.clone()).collect();
        let batches = (0..self.partitions).map(move |part| {
            let of_part = rows.iter().filter(|sent| sent.0 == part);
            Ok(Batch::of_partition(part, of_part.map(row).collect()))
        });
        Ok(Batches::new(batches.collect::<Vec<_>>().into_iter()))
    }

    fn feed(&self) -> Option<Feed> {
        Some(Feed {
            log: Arc::new(self.clone()),
            table: "events".to_string(),
            names: Names::Given,
            grows: self.partitions == 1,
            appends: true,
        })
    }

    fn arrives(&self) -> bool {
        true
    }

    fn describe(&self, _: &Request) -> String {
        "a script".to_string()
    }
}

fn script(partitions: i64, commits: Vec<(Vec<Sent>, bool)>) -> Script {
    Script {
        commits: Arc::new(commits),
        partitions,
    }
}

/// The script with facts, by a clock that says `now` seconds.
fn source(log: &Script, facts: &[(&str, &str)], now: &Arc<Mutex<i64>>) -> Source {
    let options = Options::new().with("event_time", "ts");
    let mut options = facts
        .iter()
        .fold(options, |options, (name, value)| options.with(name, *value));
    let facts = Facts::take(&mut options).unwrap();
    let now = now.clone();
    facts
        .with_clock(Arc::new(move || time(*now.lock().unwrap())))
        .apply(Source::new(nql::package::list(row_type()), log.clone()))
        .unwrap()
}

fn open(source: &Source, from: Option<&Value>) -> Box<dyn Commits> {
    let feed = source.reader.feed().unwrap();
    let wanted = Wanted {
        table: "events".to_string(),
        fields: None,
    };
    feed.log.open(&[wanted], from, &Run::new()).unwrap()
}

/// The ids of the rows of the next `count` commits, and the last position.
fn take(commits: &mut Box<dyn Commits>, count: usize) -> (Vec<i64>, Value) {
    let mut ids = Vec::new();
    let mut position = Value::Null;
    for _ in 0..count {
        let commit = commits.next(Duration::ZERO).unwrap();
        position = commit.position.unwrap();
        for (_, change) in commit.changes {
            let TableChange::Append { rows, .. } = change else {
                panic!("{change:?}");
            };
            for (_, row) in rows {
                let Value::Struct(fields) = row else {
                    panic!("{row:?}");
                };
                let Value::Int(id) = fields[0] else {
                    panic!("{fields:?}");
                };
                ids.push(id);
            }
        }
    }
    (ids, position)
}

const IDLE: [(&str, &str); 2] = [("lateness", "30s"), ("idle", "1m")];

/// Both partitions were quiet when the run stopped. While it was down for an
/// hour both had rows, none late in its partition.
#[test]
fn rows_that_came_while_the_run_was_down_are_not_late() {
    let log = script(
        2,
        vec![
            (vec![(0, 1, 0), (1, 2, 0)], true),
            (vec![], true),
            // The backlog, read in two pieces.
            (vec![(0, 3, 1000), (0, 4, 2000), (0, 5, 3600)], false),
            (vec![(1, 6, 1000), (1, 7, 2000), (1, 8, 3600)], true),
        ],
    );
    let now = Arc::new(Mutex::new(0));
    let mut commits = open(&source(&log, &IDLE, &now), None);
    assert_eq!(take(&mut commits, 1).0, [1, 2]);
    *now.lock().unwrap() = 61;
    let position = take(&mut commits, 1).1;
    *now.lock().unwrap() = 3601;
    let mut commits = open(&source(&log, &IDLE, &now), Some(&position));
    assert_eq!(take(&mut commits, 2).0, [3, 4, 5, 6, 7, 8]);
}

/// The first commit after a restart is often empty and not yet caught up: the
/// clock says nothing of what is still to be read.
#[test]
fn the_clock_waits_until_the_backlog_is_read() {
    let log = script(
        1,
        vec![
            (vec![(0, 1, 0)], true),
            (vec![], true),
            (vec![], false),
            (vec![(0, 3, 1000), (0, 4, 2000), (0, 5, 3600)], true),
        ],
    );
    let now = Arc::new(Mutex::new(0));
    let mut commits = open(&source(&log, &IDLE, &now), None);
    take(&mut commits, 1);
    *now.lock().unwrap() = 61;
    let position = take(&mut commits, 1).1;
    *now.lock().unwrap() = 3601;
    let mut commits = open(&source(&log, &IDLE, &now), Some(&position));
    assert_eq!(take(&mut commits, 2).0, [3, 4, 5]);
}

/// A copy is one in its own partition: the same in one run and followed, also
/// of a partition that nobody announced.
#[test]
fn unique_holds_within_a_partition() {
    let commits = vec![
        (vec![(0, 1, 0), (0, 1, 0)], true),
        (vec![(0, 2, 1000)], true),
        (vec![(0, 3, 2000)], true),
        (vec![(1, 1, 0), (1, 1, 0)], true),
    ];
    let facts = [("lateness", "30s"), ("unique", "id")];
    let now = Arc::new(Mutex::new(0));
    let mut session = Session::new();
    let two = script(2, commits.clone());
    session.bind("events", source(&two, &facts, &now));
    let one = session.prepare("count(events)").unwrap().run().unwrap();
    assert_eq!(one, Value::Int(4));
    // Followed since before partition 1 was made.
    let mut followed = open(&source(&script(1, commits), &facts, &now), None);
    assert_eq!(take(&mut followed, 4).0, [1, 2, 3, 1]);
}

#[test]
fn a_row_without_an_id_is_no_copy() {
    let mut session = Session::new();
    let ty = session
        .parse_type("list(struct(id: int?, ts: timestamp))")
        .unwrap();
    let row = |at| Value::Struct(vec![Value::Null, Value::Timestamp(time(at))]);
    let mut options = Options::new().with("unique", "id");
    let rows = Value::List(vec![row(1), row(2)]);
    let facts = Facts::take(&mut options).unwrap();
    session.bind("events", facts.apply(Source::value(ty, rows)).unwrap());
    let count = session.prepare("count(events)").unwrap().run().unwrap();
    assert_eq!(count, Value::Int(2));
}

/// What JSON holds: a position is kept as that.
fn is_plain(value: &Value) -> bool {
    match value {
        Value::Null | Value::Bool(_) | Value::Int(_) | Value::Text(_) => true,
        Value::List(items) => items.iter().all(is_plain),
        Value::Object(object) => object.iter().all(|(_, value)| is_plain(value)),
        _ => false,
    }
}

#[test]
fn ids_of_times_are_plain_in_a_position() {
    let log = script(
        1,
        vec![(vec![(0, 1, 0)], true), (vec![(0, 1, 0), (0, 2, 0)], true)],
    );
    let facts = [("unique", "ts")];
    let now = Arc::new(Mutex::new(0));
    let position = take(&mut open(&source(&log, &facts, &now), None), 1).1;
    assert!(is_plain(&position), "{position:?}");
    let mut commits = open(&source(&log, &facts, &now), Some(&position));
    assert_eq!(take(&mut commits, 1).0, [] as [i64; 0]);
}

/// Without a state nothing goes on from a position, which then holds no ids: a
/// place that records positions would be given all of them each time.
#[test]
fn a_position_without_a_state_holds_no_ids() {
    let log = script(1, vec![(vec![(0, 1, 0), (0, 2, 0)], true)]);
    let now = Arc::new(Mutex::new(0));
    let mut session = Session::new();
    session.bind("events", source(&log, &[("unique", "id")], &now));
    let prepared = session.prepare("count(events)").unwrap();
    let mut following = prepared.follow(Run::new()).unwrap();
    let positions = loop {
        let moved = following.next(Duration::from_millis(5)).unwrap();
        if let Some(positions) = moved.positions {
            break positions;
        }
    };
    let Value::Object(positions) = positions else {
        panic!("{positions:?}");
    };
    let Some(Value::Object(events)) = positions.get("events") else {
        panic!("{positions:?}");
    };
    assert_eq!(events.get("seen"), Some(&Value::List(Vec::new())));
}

#[test]
fn late_rows_are_written_once() {
    let path = std::env::temp_dir().join(format!("nql-late-twice-{}", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let log = script(1, vec![(vec![(0, 1, 100), (0, 2, 10)], true)]);
    let now = Arc::new(Mutex::new(0));
    let facts = [("lateness", "30s"), ("late", path.to_str().unwrap())];
    let query = "{a: count(events), b: events[id > 0].id, c: sum(events.id)}";
    // Each run, and each mention of the source in it, reads the row again.
    for _ in 0..2 {
        let mut session = Session::new();
        session.bind("events", source(&log, &facts, &now));
        let prepared = session.prepare(query).unwrap();
        prepared.run().unwrap();
        let mut following = prepared.follow(Run::new()).unwrap();
        while !following.next(Duration::from_millis(5)).unwrap().ended {}
        assert_eq!(session.set_aside()[0].1.late, 1);
    }
    let late = std::fs::read_to_string(&path).unwrap();
    assert_eq!(late.lines().count(), 1, "{late}");
    let _ = std::fs::remove_file(&path);
}

/// Rows 1 to `ROWS`, whose reader makes its log anew for each feed, read at a
/// different pace by each: as a topic read by two consumers.
#[derive(Clone, Default)]
struct Numbers(Arc<AtomicU64>);

const ROWS: i64 = 40;

struct Counting {
    at: i64,
    pace: u64,
}

impl Commits for Counting {
    fn next(&mut self, _wait: Duration) -> Result<Commit> {
        std::thread::sleep(Duration::from_millis(self.pace));
        let mut changes = Vec::new();
        if self.at < ROWS {
            self.at += 1;
            let rows = vec![(Id::of_value(&Value::Int(self.at)), Value::Int(self.at))];
            changes.push((0, TableChange::Append { part: 0, rows }));
        }
        Ok(Commit {
            changes,
            position: Some(Value::Int(self.at)),
            time: None,
            caught_up: true,
            ended: self.at == ROWS,
        })
    }
}

impl Log for Numbers {
    fn open(&self, _: &[Wanted], from: Option<&Value>, _: &Run) -> Result<Box<dyn Commits>> {
        let at = match from {
            Some(Value::Int(at)) => *at,
            _ => 0,
        };
        let pace = 1 + 2 * (self.0.fetch_add(1, Ordering::Relaxed) % 2);
        Ok(Box::new(Counting { at, pace }))
    }

    fn describe(&self) -> String {
        "numbers".to_string()
    }
}

impl Reader for Numbers {
    fn read(&self, _: &[nql::package::Key], _: &Request, _: &Run) -> Result<Batches> {
        Ok(Batches::of_rows((1..=ROWS).map(Value::Int).collect()))
    }

    fn feed(&self) -> Option<Feed> {
        Some(Feed {
            log: Arc::new(self.clone()),
            table: "n".to_string(),
            names: Names::Given,
            grows: true,
            appends: true,
        })
    }

    fn describe(&self, _: &Request) -> String {
        "numbers".to_string()
    }
}

#[test]
fn a_source_read_twice_is_one_log_also_after_a_restart() {
    let mut session = Session::new();
    let ty = nql::package::list(primitive(&PrimitiveType::new("int")));
    session.bind("n", Source::new(ty, Numbers::default()));
    let prepared = session.prepare("{count: count(n), sum: sum(n)}").unwrap();
    let expected = prepared.run().unwrap();
    let (place, state, faults) = (Memory::default(), Memory::default(), Faults::default());
    let keep = || {
        let read = state.clone();
        let mut keeping = Keeping::new(place.replica(&faults));
        let replicated = Replicated::new(state.replica(&faults), move || Ok(read.rows()));
        keeping.state = Some(Box::new(replicated));
        prepared.keep(Run::new(), keeping).unwrap()
    };
    // The rows are 1, 2, …: at every moment the sum is that of the count.
    let value = || {
        let value = place.0.lock().unwrap().value.as_ref().map(|v| v.to_value());
        if let Some(Value::Struct(fields)) = &value {
            let (Value::Int(count), Value::Int(sum)) = (&fields[0], &fields[1]) else {
                panic!("{fields:?}");
            };
            assert_eq!(*sum, count * (count + 1) / 2, "no input gives this");
        }
        value
    };
    let mut kept = keep();
    for _ in 0..10 {
        kept.next(Duration::from_millis(1)).unwrap();
        value();
    }
    drop(kept);
    let mut kept = keep();
    while !kept.next(Duration::from_millis(1)).unwrap().ended {
        value();
    }
    kept.finish().unwrap();
    assert_eq!(value(), Some(expected));
}

#[test]
fn sessions_refuses_a_negative_gap() {
    let query = "sessions([{t: \"2026-01-01\"::timestamp}], at: t, gap: \"-5 minutes\")";
    let error = Session::new().prepare(query).err().expect("refused");
    assert!(error.message.contains("not negative"), "{}", error.message);
}
