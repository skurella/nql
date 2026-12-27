//! Facts of a source: over random logs in several partitions, a single run, a
//! followed one and a model written plainly here keep the same rows; a quiet
//! partition stops counting; a restart decides alike.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use nql::change::{apply, Held, Key as Id};
use nql::package::prelude::*;
use nql::package::{Aside, Commit, Commits, Counts, Facts, Feed, Log, Names, TableChange, Wanted};
use nql::session::Session;
use nql::types::element::PrimitiveType;
use nql::types::time::Timestamp;

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n.max(1)
    }
}

/// A row as it arrives: its partition, id, seconds and value.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Sent {
    part: i64,
    id: i64,
    at: i64,
    v: i64,
}

const START: i64 = 1_700_000_000;

fn time(at: i64) -> Timestamp {
    Timestamp {
        secs: START + at,
        nanos: 0,
    }
}

/// The time of a row that has none.
const UNTIMED: i64 = i64::MIN;

fn row(sent: &Sent) -> Value {
    let at = match sent.at {
        UNTIMED => Value::Null,
        at => Value::Timestamp(time(at)),
    };
    Value::Struct(vec![Value::Int(sent.id), at, Value::Int(sent.v)])
}

fn row_type() -> NqlType {
    let int = || primitive(&PrimitiveType::new("int"));
    let ts = primitive(&PrimitiveType::new("timestamp"));
    let fields = vec![field("id", int()), field("ts", ts), field("v", int())];
    NqlType::structure(fields, false)
}

/// A log whose commits are of the sizes `chunks` says, in the order the rows
/// were sent. Its position is how many rows it has given.
#[derive(Clone)]
struct Scripted {
    rows: Arc<Mutex<Vec<Sent>>>,
    partitions: i64,
    chunk: u64,
}

struct Reading {
    log: Scripted,
    at: usize,
    rng: Rng,
    declared: bool,
}

impl Commits for Reading {
    fn next(&mut self, _wait: Duration) -> Result<Commit> {
        let rows = self.log.rows.lock().unwrap();
        let mut changes = Vec::new();
        if !self.declared {
            let parts = 0..self.log.partitions;
            changes.extend(parts.map(|part| (0, TableChange::Append { part, rows: vec![] })));
            self.declared = true;
        }
        let take = (self.rng.below(self.log.chunk) as usize + 1).min(rows.len() - self.at);
        for (offset, sent) in rows.iter().enumerate().skip(self.at).take(take) {
            let id = Id::tuple(&[
                Id::of_value(&Value::Int(sent.part)),
                Id::of_value(&Value::Int(offset as i64)),
            ]);
            let change = TableChange::Append {
                part: sent.part,
                rows: vec![(id, row(sent))],
            };
            changes.push((0, change));
        }
        self.at += take;
        let done = self.at == rows.len();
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
        Ok(Box::new(Reading {
            log: self.clone(),
            at,
            rng: Rng(at as u64 * 7 + 3),
            declared: from.is_some(),
        }))
    }

    fn describe(&self) -> String {
        "a script".to_string()
    }
}

impl Reader for Scripted {
    /// Each partition's rows, one partition after another.
    fn read(&self, _: &[nql::package::Key], _: &Request, _: &Run) -> Result<Batches> {
        let rows = self.rows.lock().unwrap().clone();
        let batches = (0..self.partitions).map(move |part| {
            let of_part = rows.iter().filter(|sent| sent.part == part);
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
            appends: false,
        })
    }

    fn arrives(&self) -> bool {
        true
    }

    fn describe(&self, _: &Request) -> String {
        "a script".to_string()
    }
}

/// Facts as a configuration writes them.
#[derive(Clone, Copy, Debug)]
struct Given {
    lateness: Option<i64>,
    max_ahead: Option<i64>,
    unique: bool,
    idle: Option<i64>,
}

fn facts(given: Given, now: &Arc<Mutex<i64>>) -> Facts {
    facts_late(given, now, None)
}

/// `facts`, with the rows set aside written to `late`.
fn facts_late(given: Given, now: &Arc<Mutex<i64>>, late: Option<&Path>) -> Facts {
    let mut options = Options::new().with("event_time", "ts");
    if let Some(late) = late {
        options = options.with("late", late.to_str().unwrap());
    }
    let seconds = |n: i64| format!("{n}s");
    if let Some(n) = given.lateness {
        options = options.with("lateness", seconds(n));
    }
    if let Some(n) = given.max_ahead {
        options = options.with("max_ahead", seconds(n));
    }
    if let Some(n) = given.idle {
        options = options.with("idle", seconds(n));
    }
    if given.unique {
        options = options.with("unique", "id");
    }
    let facts = Facts::take(&mut options).unwrap();
    assert_eq!(options, Options::new());
    let now = now.clone();
    facts.with_clock(Arc::new(move || time(*now.lock().unwrap())))
}

fn source(log: &Scripted, given: Given, now: &Arc<Mutex<i64>>) -> Source {
    let ty = nql::package::list(row_type());
    facts(given, now)
        .apply(Source::new(ty, log.clone()))
        .unwrap()
}

/// The clock the model and the test's facts read, in seconds from the start.
const NOW: i64 = 1_000;

/// The rows that are the source's, plainly: each against what its own
/// partition held before it.
fn model(rows: &[Sent], partitions: i64, given: Given) -> (Vec<Sent>, Counts) {
    let mut kept = Vec::new();
    let mut counts = Counts::default();
    // Each id's first time, until the watermark passes it.
    let mut ids = HashMap::new();
    // Partition by partition, as a single run reads.
    for part in 0..partitions {
        let mut greatest = None;
        for sent in rows.iter().filter(|sent| sent.part == part) {
            if sent.at == UNTIMED {
                counts.untimed += 1;
                continue;
            }
            if given.max_ahead.is_some_and(|ahead| sent.at > NOW + ahead) {
                counts.ahead += 1;
                continue;
            }
            let watermark = greatest.zip(given.lateness).map(|(g, l): (i64, i64)| g - l);
            if watermark.is_some_and(|w| sent.at < w) {
                counts.late += 1;
                continue;
            }
            greatest = greatest.max(Some(sent.at));
            if given.unique {
                let first = ids.get(&(part, sent.id));
                let passed = |first: &i64| watermark.is_some_and(|w| *first < w);
                if first.is_some_and(|first| !passed(first)) {
                    counts.copies += 1;
                    continue;
                }
                ids.insert((part, sent.id), sent.at);
            }
            kept.push(*sent);
        }
    }
    (kept, counts)
}

/// Random rows: times that mostly rise, some far back or ahead, and copies.
fn sent(rng: &mut Rng, partitions: i64) -> Vec<Sent> {
    let mut rows: Vec<Sent> = Vec::new();
    let mut clock = vec![0; partitions as usize];
    for id in 0..(10 + rng.below(60)) as i64 {
        if !rows.is_empty() && rng.below(8) == 0 {
            // A copy: the same row, on any partition.
            let copy = rows[rng.below(rows.len() as u64) as usize];
            rows.push(Sent {
                part: rng.below(partitions as u64) as i64,
                ..copy
            });
            continue;
        }
        let part = rng.below(partitions as u64) as i64;
        clock[part as usize] += rng.below(20) as i64;
        let at = match rng.below(12) {
            0 => clock[part as usize] - rng.below(100) as i64,
            1 => NOW + rng.below(100) as i64,
            _ => clock[part as usize],
        };
        let v = rng.below(5) as i64;
        rows.push(Sent { part, id, at, v });
    }
    rows
}

const QUERIES: &[&str] = &[
    "sort(events, by: {id, ts, v}).{id, ts, v}",
    "count(events)",
    "sum(events.v)",
    "sort(group(events, by: {v}).{v, n: count(value), last: max(value.ts)}, by: {v})",
];

fn session(source: Source) -> Session {
    let mut session = Session::new();
    session.bind("events", source);
    session
}

fn followed(session: &Session, query: &str) -> Value {
    let prepared = session.prepare(query).unwrap();
    let mut following = prepared.follow(Run::new()).unwrap();
    let mut value = Held::Value(Value::Null);
    loop {
        let moved = following.next(Duration::from_millis(5)).unwrap();
        assert_eq!(moved.error, None);
        if let Some(change) = moved.change {
            value = apply(&value, &change).unwrap();
        }
        if moved.ended {
            break value.to_value();
        }
    }
}

#[test]
fn one_run_a_followed_one_and_the_model_keep_the_same_rows() {
    let now = Arc::new(Mutex::new(NOW));
    let mut compared = 0;
    for seed in 1..150 {
        let mut rng = Rng(seed * 2_654_435_761);
        let partitions = 1 + rng.below(3) as i64;
        let rows = sent(&mut rng, partitions);
        let lateness = (rng.below(5) != 0).then(|| rng.below(60) as i64);
        let given = Given {
            lateness,
            max_ahead: (rng.below(2) == 0).then_some(30),
            unique: rng.below(2) == 0,
            idle: None,
        };
        let log = Scripted {
            rows: Arc::new(Mutex::new(rows.clone())),
            partitions,
            chunk: 1 + rng.below(9),
        };
        let (kept, counts) = model(&rows, partitions, given);
        // The same query over the kept rows alone, with no facts.
        let plain = session(Source::value(
            nql::package::list(row_type()),
            Value::List(kept.iter().map(row).collect()),
        ));
        for query in QUERIES {
            let expected = plain.prepare(query).unwrap().run().unwrap();
            let one = source(&log, given, &now);
            let aside = one.reader.aside();
            let ran = session(one).prepare(query).unwrap().run().unwrap();
            assert_eq!(ran, expected, "seed {seed} {given:?} {query} {rows:?}");
            let other = source(&log, given, &now);
            let follow = followed(&session(other.clone()), query);
            assert_eq!(follow, expected, "seed {seed} {given:?} {query} {rows:?}");
            for counted in [aside, other.reader.aside()] {
                let counted = counted.as_deref().map(Aside::counts);
                assert_eq!(counted.unwrap_or_default(), counts, "seed {seed} {given:?}");
            }
            compared += 1;
        }
    }
    println!("compared {compared}");
}

/// The ids and times a source's log gives, commit by commit.
fn taken(commit: Commit) -> Vec<Value> {
    let changes = commit.changes.into_iter();
    changes
        .flat_map(|(_, change)| match change {
            TableChange::Append { rows, .. } => rows,
            other => panic!("{other:?}"),
        })
        .map(|(_, row)| row)
        .collect()
}

#[test]
fn a_restart_decides_alike() {
    let now = Arc::new(Mutex::new(NOW));
    for seed in 1..300 {
        let mut rng = Rng(seed * 2_654_435_761);
        let partitions = 1 + rng.below(3) as i64;
        let rows = sent(&mut rng, partitions);
        let given = Given {
            lateness: Some(rng.below(40) as i64),
            max_ahead: Some(30),
            unique: true,
            idle: None,
        };
        // One row per commit, so that both runs see the same commits.
        let log = Scripted {
            rows: Arc::new(Mutex::new(rows.clone())),
            partitions,
            chunk: 1,
        };
        let open = |from: Option<&Value>| {
            let feed = source(&log, given, &now).reader.feed().unwrap();
            let wanted = [Wanted {
                table: feed.table.clone(),
                fields: None,
            }];
            feed.log.open(&wanted, from, &Run::new()).unwrap()
        };
        let through = |mut commits: Box<dyn Commits>, restarts: bool, rng: &mut Rng| {
            let mut found = Vec::new();
            loop {
                let commit = commits.next(Duration::ZERO).unwrap();
                let (ended, position) = (commit.ended, commit.position.clone());
                found.extend(taken(commit));
                if ended {
                    break found;
                }
                if restarts && rng.below(3) == 0 {
                    commits = open(position.as_ref());
                }
            }
        };
        let whole = through(open(None), false, &mut rng);
        let broken = through(open(None), true, &mut rng);
        assert_eq!(broken, whole, "seed {seed} {given:?} {rows:?}");
    }
}

/// Rows of two partitions with copies at every distance around `lateness`,
/// rows ahead of the clock and rows without a time.
fn repeated(rng: &mut Rng, lateness: i64) -> Vec<Sent> {
    let mut rows: Vec<Sent> = Vec::new();
    let mut clock = [0i64; 2];
    let around = |rng: &mut Rng| rng.below(4 * lateness as u64 + 5) as i64 - 2 * lateness - 2;
    for id in 0..(5 + rng.below(60)) as i64 {
        let part = rng.below(2) as i64;
        clock[part as usize] += rng.below(lateness as u64 + 2) as i64;
        let now = clock[part as usize];
        let at = match rng.below(20) {
            0 => NOW + 30 + around(rng),
            1 => UNTIMED,
            _ => now + around(rng).min(0),
        };
        let v = rng.below(5) as i64;
        match rows.len() {
            // A row sent again: its id, on either partition, at a time near
            // the first one's or the partition's.
            n if n > 0 && rng.below(3) == 0 => {
                let earlier = rows[n - 1 - rng.below(n.min(12) as u64) as usize];
                let near = if rng.below(2) == 0 { earlier.at } else { now };
                let at = match (rng.below(8), near) {
                    (0, _) | (_, UNTIMED) => at,
                    (1, _) => earlier.at,
                    _ => near + around(rng),
                };
                let part = match rng.below(5) {
                    0 => part,
                    _ => earlier.part,
                };
                rows.push(Sent {
                    part,
                    at,
                    v,
                    ..earlier
                });
            }
            _ => rows.push(Sent { part, id, at, v }),
        }
    }
    rows
}

/// What a followed source gives of each partition, its log opened again after
/// some commits: with the ids in the position, or kept entry by entry.
fn cut(
    log: &Scripted,
    given: Given,
    keeps: bool,
    restarts: u64,
    rng: &mut Rng,
) -> BTreeMap<i64, Vec<Value>> {
    let now = Arc::new(Mutex::new(NOW));
    let mut entries: BTreeMap<String, (Value, Value)> = BTreeMap::new();
    let open = |from: Option<&Value>, entries: &BTreeMap<String, (Value, Value)>| {
        let feed = source(log, given, &now).reader.feed().unwrap();
        let wanted = [Wanted {
            table: feed.table.clone(),
            fields: None,
        }];
        let run = Run::new();
        match keeps {
            true => {
                let kept = entries.values().cloned().collect();
                feed.log.open_keeping(&wanted, from, kept, &run).unwrap()
            }
            false => feed.log.open(&wanted, from, &run).unwrap(),
        }
    };
    let mut commits = open(None, &entries);
    let mut found: BTreeMap<i64, Vec<Value>> = BTreeMap::new();
    loop {
        let commit = commits.next(Duration::ZERO).unwrap();
        for (_, change) in commit.changes {
            let TableChange::Append { part, rows } = change else {
                panic!("{change:?}");
            };
            let of_part = found.entry(part).or_default();
            of_part.extend(rows.into_iter().map(|(_, row)| row));
        }
        for (key, value) in commits.remembered() {
            let name = format!("{key:?}");
            match value {
                Some(value) => entries.insert(name, (key, value)),
                None => entries.remove(&name),
            };
        }
        if commit.ended {
            break found;
        }
        if restarts > 0 && rng.below(restarts) == 0 {
            commits = open(commit.position.as_ref(), &entries);
        }
    }
}

#[test]
fn however_rows_are_cut_into_commits_they_are_decided_alike() {
    let now = Arc::new(Mutex::new(NOW));
    let (mut copies, mut again) = (0, 0);
    for seed in 1..600 {
        let mut rng = Rng(seed * 2_654_435_761);
        let lateness = rng.below(8) as i64;
        let rows = repeated(&mut rng, lateness);
        let given = Given {
            lateness: (rng.below(8) != 0).then_some(lateness),
            max_ahead: Some(30),
            unique: true,
            idle: None,
        };
        let mut log = Scripted {
            rows: Arc::new(Mutex::new(rows.clone())),
            partitions: 2,
            chunk: 1,
        };

        // One run, which is what the model keeps.
        let (kept, counts) = model(&rows, 2, given);
        let mut one: BTreeMap<i64, Vec<Value>> = BTreeMap::new();
        for sent in &kept {
            one.entry(sent.part).or_default().push(row(sent));
        }
        let reader = source(&log, given, &now).reader;
        let mut read: BTreeMap<i64, Vec<Value>> = BTreeMap::new();
        for batch in reader
            .read(&[Vec::new()], &Request::default(), &Run::new())
            .unwrap()
        {
            let batch = batch.unwrap();
            let part = batch.part();
            let rows = batch.into_rows();
            if !rows.is_empty() {
                read.entry(part).or_default().extend(rows);
            }
        }
        assert_eq!(read, one, "seed {seed} {given:?} {rows:?}");
        copies += counts.copies;
        let ids: std::collections::HashSet<_> = kept.iter().map(|s| (s.part, s.id)).collect();
        again += kept.len() - ids.len();

        for chunk in [1, 2, 3, 7, 100] {
            log.chunk = chunk;
            for (keeps, restarts) in [(false, 0), (false, 2), (true, 0), (true, 2), (true, 5)] {
                let cut = cut(&log, given, keeps, restarts, &mut rng);
                assert_eq!(
                    cut, one,
                    "seed {seed} chunk {chunk} keeps {keeps} restarts {restarts} {given:?} {rows:?}"
                );
            }
        }
    }
    // Both happen: copies dropped, and ids that came again once forgotten.
    assert!(copies > 500 && again > 500, "{copies} {again}");
}

/// A producer that stamps each attempt: the id comes again, later than the
/// lateness after its first row's time, or within it.
#[test]
fn an_id_sent_again_with_a_later_time() {
    let now = Arc::new(Mutex::new(NOW));
    let given = Given {
        lateness: Some(5),
        max_ahead: None,
        unique: true,
        idle: None,
    };
    let of = |id, at| Sent {
        part: 0,
        id,
        at,
        v: 0,
    };
    for (times, kept) in [([0, 60, 61], 3), ([0, 4, 5], 2)] {
        let log = Scripted {
            rows: Arc::new(Mutex::new(vec![
                of(1, times[0]),
                of(2, times[1]),
                of(1, times[2]),
            ])),
            partitions: 1,
            chunk: 1,
        };
        let one = source(&log, given, &now);
        let ran = session(one.clone()).prepare("count(events)").unwrap().run();
        assert_eq!(ran.unwrap(), Value::Int(kept), "{times:?}");
        assert_eq!(followed(&session(one), "count(events)"), Value::Int(kept));
    }
}

/// The lines of the file at `path`, sorted.
fn lines(path: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    lines.sort();
    lines
}

/// Single runs, follows cut short, follows that go on from a position and runs
/// stopped between their two writes, over a log that grows: by one source, as
/// in one process, or by a new one, as in another.
#[test]
fn a_row_set_aside_is_written_once_however_it_is_read() {
    let directory = std::env::temp_dir().join(format!("nql-late-mix-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).unwrap();
    let now = Arc::new(Mutex::new(NOW));
    let (mut alike, mut cut_short) = (0, 0);
    for seed in 1..250 {
        let mut rng = Rng(seed * 2_654_435_761);
        let lateness = rng.below(8) as i64;
        let rows = repeated(&mut rng, lateness);
        let given = Given {
            lateness: Some(lateness),
            max_ahead: Some(30),
            unique: rng.below(2) == 0,
            idle: None,
        };
        let log = Scripted {
            rows: Arc::default(),
            partitions: 2,
            chunk: 1 + rng.below(5),
        };
        let path = directory.join(format!("{seed}.ndjson"));
        let places = directory.join(format!("{seed}.ndjson.places"));
        let make = |late: &Path| {
            let ty = nql::package::list(row_type());
            let facts = facts_late(given, &now, Some(late));
            facts.apply(Source::new(ty, log.clone())).unwrap()
        };
        let wanted = [Wanted {
            table: "events".to_string(),
            fields: None,
        }];
        let same = make(&path);
        let mut position: Option<Value> = None;
        let mut upto = 0;
        for pass in 0..12 {
            let last = pass == 11;
            upto = match last {
                true => rows.len(),
                false => (upto + rng.below(12) as usize).min(rows.len()),
            };
            *log.rows.lock().unwrap() = rows[..upto].to_vec();
            let source = match rng.below(2) {
                0 => same.clone(),
                _ => make(&path),
            };
            match if last { 0 } else { rng.below(3) } {
                0 => {
                    let read = source
                        .reader
                        .read(&[Vec::new()], &Request::default(), &Run::new());
                    read.unwrap().collect_rows().unwrap();
                }
                kind => {
                    let from = position.as_ref().filter(|_| kind == 2);
                    let feed = source.reader.feed().unwrap();
                    let mut commits = feed.log.open(&wanted, from, &Run::new()).unwrap();
                    for _ in 0..rng.below(8) {
                        let commit = commits.next(Duration::ZERO).unwrap();
                        position = commit.position.clone();
                        if commit.ended {
                            break;
                        }
                    }
                    cut_short += 1;
                }
            }
            // Stopped before the last notes were written.
            if !last && rng.below(4) == 0 {
                let notes = std::fs::read_to_string(&places).unwrap_or_default();
                let notes: Vec<&str> = notes.split_inclusive('\n').collect();
                let kept = notes.len() - (rng.below(3) as usize).min(notes.len());
                std::fs::write(&places, notes[..kept].concat()).unwrap();
            }
        }

        // What one run of it all writes, to a file of its own.
        let once = directory.join(format!("{seed}.once"));
        let source = make(&once);
        let read = source
            .reader
            .read(&[Vec::new()], &Request::default(), &Run::new());
        read.unwrap().collect_rows().unwrap();
        let expected = lines(&once);
        let (_, counts) = model(&rows, 2, given);
        let aside = counts.late + counts.ahead + counts.untimed;
        assert_eq!(expected.len() as u64, aside, "seed {seed} {rows:?}");
        assert_eq!(lines(&path), expected, "seed {seed} {given:?} {rows:?}");
        let mut distinct = expected.clone();
        distinct.dedup();
        alike += expected.len() - distinct.len();

        // A file that is deleted is written again.
        let _ = std::fs::remove_file(&path);
        let read = same
            .reader
            .read(&[Vec::new()], &Request::default(), &Run::new());
        read.unwrap().collect_rows().unwrap();
        assert_eq!(lines(&path), expected, "seed {seed} again");
    }
    // Rows that are alike, at places of their own, and follows cut short.
    assert!(alike > 20 && cut_short > 500, "{alike} {cut_short}");
    std::fs::remove_dir_all(&directory).unwrap();
}

/// A log that gives the commit put in it, or an empty one.
#[derive(Clone, Default)]
struct Fed(Arc<Mutex<Vec<Sent>>>);

struct FedCommits {
    log: Fed,
    given: i64,
}

impl Commits for FedCommits {
    fn next(&mut self, _wait: Duration) -> Result<Commit> {
        let rows = std::mem::take(&mut *self.log.0.lock().unwrap());
        let changes = rows
            .iter()
            .map(|sent| {
                self.given += 1;
                let id = Id::of_value(&Value::Int(self.given));
                let change = TableChange::Append {
                    part: sent.part,
                    rows: vec![(id, row(sent))],
                };
                (0, change)
            })
            .collect();
        Ok(Commit {
            changes,
            position: Some(Value::Int(self.given)),
            time: None,
            caught_up: true,
            ended: false,
        })
    }
}

impl Log for Fed {
    fn open(&self, _: &[Wanted], from: Option<&Value>, _: &Run) -> Result<Box<dyn Commits>> {
        let given = match from {
            Some(Value::Int(given)) => *given,
            _ => 0,
        };
        Ok(Box::new(FedCommits {
            log: self.clone(),
            given,
        }))
    }

    fn describe(&self) -> String {
        "fed by hand".to_string()
    }
}

impl Reader for Fed {
    fn read(&self, _: &[nql::package::Key], _: &Request, _: &Run) -> Result<Batches> {
        Ok(Batches::of_rows(Vec::new()))
    }

    fn feed(&self) -> Option<Feed> {
        Some(Feed {
            log: Arc::new(self.clone()),
            table: "events".to_string(),
            names: Names::Given,
            grows: false,
            appends: false,
        })
    }

    fn arrives(&self) -> bool {
        true
    }

    fn describe(&self, _: &Request) -> String {
        "fed by hand".to_string()
    }
}

#[test]
fn a_quiet_partition_stops_counting_and_the_clock_takes_over() {
    let now = Arc::new(Mutex::new(0));
    let given = Given {
        lateness: Some(10),
        max_ahead: None,
        unique: false,
        idle: Some(60),
    };
    let log = Fed::default();
    let make = || {
        let ty = nql::package::list(row_type());
        let source = facts(given, &now).apply(Source::new(ty, log.clone()));
        source.unwrap().reader.feed().unwrap()
    };
    let wanted = [Wanted {
        table: "events".to_string(),
        fields: None,
    }];
    let feed = make();
    let mut commits = feed.log.open(&wanted, None, &Run::new()).unwrap();
    let step = |commits: &mut Box<dyn Commits>, at: i64, rows: &[(i64, i64)]| {
        *now.lock().unwrap() = at;
        let rows = rows.iter().map(|&(part, at)| Sent {
            part,
            id: at,
            at,
            v: 0,
        });
        log.0.lock().unwrap().extend(rows);
        let commit = commits.next(Duration::ZERO).unwrap();
        let position = commit.position.clone().unwrap();
        let watermark = commits.watermark().map(|w| w.secs - START);
        (taken(commit).len(), watermark, position)
    };
    let seen = |(rows, watermark, _): (usize, Option<i64>, Value)| (rows, watermark);

    // Both count: the watermark is the lesser one's.
    assert_eq!(
        seen(step(&mut commits, 0, &[(0, 100), (1, 50)])),
        (2, Some(40))
    );
    assert_eq!(seen(step(&mut commits, 30, &[(0, 200)])), (1, Some(40)));
    // Partition 1 has been quiet for a minute.
    assert_eq!(seen(step(&mut commits, 61, &[])), (0, Some(190)));
    // It comes back: rows before what was passed without it are late.
    let (rows, watermark, position) = step(&mut commits, 70, &[(1, 120), (1, 195)]);
    assert_eq!((rows, watermark), (1, Some(190)));
    // With all quiet the clock moves it, and a restart knows.
    let (_, watermark, position_later) = step(&mut commits, 1_000, &[]);
    assert_eq!(watermark, Some(990));
    let mut resumed = make()
        .log
        .open(&wanted, Some(&position_later), &Run::new())
        .unwrap();
    assert_eq!(
        seen(step(&mut resumed, 1_001, &[(0, 900), (0, 995)])),
        (1, Some(990))
    );
    // From the earlier position the clock had not spoken yet.
    let mut earlier = make()
        .log
        .open(&wanted, Some(&position), &Run::new())
        .unwrap();
    assert_eq!(seen(step(&mut earlier, 1_002, &[(0, 900)])), (1, Some(190)));
}

#[test]
fn facts_that_do_not_fit_are_refused() {
    let log = Scripted {
        rows: Arc::default(),
        partitions: 1,
        chunk: 1,
    };
    let refused = |options: Options| {
        let mut options = options;
        let ty = nql::package::list(row_type());
        let applied =
            Facts::take(&mut options).and_then(|facts| facts.apply(Source::new(ty, log.clone())));
        applied.err().map(|e| e.0.to_string()).unwrap_or_default()
    };
    let with = |pairs: &[(&str, &str)]| {
        pairs.iter().fold(Options::new(), |options, (name, value)| {
            options.with(name, *value)
        })
    };
    assert_eq!(
        refused(with(&[("lateness", "30s")])),
        "lateness needs event_time"
    );
    assert_eq!(
        refused(with(&[("event_time", "v")])),
        "event_time: 'v' must be a date or a timestamp that is never null"
    );
    assert_eq!(
        refused(with(&[("event_time", "when")])),
        "event_time: the rows have no field 'when'"
    );
    assert_eq!(refused(with(&[("idle", "1m")])), "idle needs lateness");
    assert!(refused(with(&[("lateness", "soon")])).starts_with("lateness:"));
}

#[test]
fn late_rows_go_where_late_says() {
    let file = std::env::temp_dir().join(format!("nql-late-{}.ndjson", std::process::id()));
    let _ = std::fs::remove_file(&file);
    let log = Scripted {
        rows: Arc::new(Mutex::new(vec![
            Sent {
                part: 0,
                id: 1,
                at: 100,
                v: 1,
            },
            Sent {
                part: 0,
                id: 2,
                at: 20,
                v: 2,
            },
        ])),
        partitions: 1,
        chunk: 5,
    };
    let mut session = Session::new();
    let mut options = Options::new()
        .with("event_time", "ts")
        .with("lateness", "30s")
        .with("late", file.to_str().unwrap());
    let facts = Facts::take(&mut options).unwrap();
    let ty = nql::package::list(row_type());
    session.bind("events", facts.apply(Source::new(ty, log)).unwrap());
    let ran = session.prepare("count(events)").unwrap().run().unwrap();
    assert_eq!(ran, Value::Int(1));
    let late = std::fs::read_to_string(&file).unwrap();
    assert_eq!(
        late,
        "{\"id\": 2, \"ts\": \"2023-11-14T22:13:40Z\", \"v\": 2}\n"
    );
    let _ = std::fs::remove_file(&file);
    assert_eq!(session.set_aside()[0].1.late, 1);
}

/// A clock is followed: what leaves a window of time leaves as it moves on.
#[test]
fn a_followed_query_sees_the_clock_move_on() {
    let mut session = Session::new().with(nql::package::clock::package());
    let every = Options::new().with("every", "20ms");
    session.open("now", "clock", every).unwrap();
    let just = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    // One second apart, so that one leaves the last three seconds each second.
    let rows = (-2..=0).map(|ago| {
        let ts = Value::Timestamp(Timestamp {
            secs: just + ago,
            nanos: 0,
        });
        Value::Struct(vec![Value::Int(-ago), ts, Value::Int(0)])
    });
    let ty = nql::package::list(row_type());
    session.bind("events", Source::value(ty, Value::List(rows.collect())));
    let query = "count(events[ts > add_seconds(now, -3)])";
    let prepared = session.prepare(query).unwrap();
    let mut following = prepared.follow(Run::new()).unwrap();
    let mut counts = Vec::new();
    let mut result = Held::Value(Value::Null);
    let until = std::time::Instant::now() + Duration::from_secs(10);
    while counts.last() != Some(&Value::Int(0)) {
        assert!(std::time::Instant::now() < until, "{counts:?}");
        let moved = following.next(Duration::from_millis(5)).unwrap();
        if let Some(change) = &moved.change {
            result = apply(&result, change).unwrap();
            counts.push(result.to_value());
        }
    }
    assert!(counts.len() >= 3, "{counts:?}");
}

/// `changes: false` reads a source once, however it could change.
#[test]
fn a_source_that_is_read_once_is_not_followed() {
    let log = Scripted {
        rows: Arc::default(),
        partitions: 1,
        chunk: 1,
    };
    let mut options = Options::new().with("changes", false);
    let facts = Facts::take(&mut options).unwrap();
    let ty = nql::package::list(row_type());
    let source = facts.apply(Source::new(ty, log)).unwrap();
    assert!(source.reader.feed().is_none());
    assert!(!session(source)
        .prepare("count(events)")
        .unwrap()
        .can_change());
}
