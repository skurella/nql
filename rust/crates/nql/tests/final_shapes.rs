//! Final rows over generated queries and logs: joins by one key and by links
//! of two keys and two hops, a log against itself, bounds strict or not and
//! moved, windows of seconds up to months, times within a second, several
//! partitions, rows set aside by `lateness`, `max_ahead` and `idle`. Every
//! query that is accepted gives, each once, the rows a single run gives over
//! the rows the facts kept.
//!
//! `NQL_SHAPES` sets how many are generated, `NQL_SHAPE` runs one seed.

use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use nql::change::{apply, Held, Key as Id};
use nql::package::prelude::*;
use nql::package::{Commit, Commits, Facts, Feed, Log, Names, TableChange, Wanted};
use nql::session::Session;
use nql::types::element::PrimitiveType;
use nql::types::time::Timestamp;

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n.max(1)
    }

    fn pick<'t>(&mut self, items: &[&'t str]) -> &'t str {
        items[self.below(items.len() as u64) as usize]
    }
}

const LOGS: [&str; 3] = ["orders", "payments", "items"];
const START: i64 = 1_700_000_040;
const MILLI: i64 = 1_000_000;

/// How far apart rows are, and what a step of a bound is.
#[derive(Clone, Copy, Debug)]
struct Scale {
    /// In milliseconds.
    step: i64,
}

#[derive(Clone, Copy, Debug)]
struct Sent {
    part: i64,
    id: i64,
    /// Milliseconds after the start.
    at: i64,
    k1: i64,
    k2: i64,
    /// The id of the row of the log before that it is about.
    of: i64,
    v: i64,
}

fn time(millis: i64) -> Timestamp {
    Timestamp {
        secs: START + millis.div_euclid(1000),
        nanos: (millis.rem_euclid(1000) * MILLI) as u32,
    }
}

fn row(sent: &Sent) -> Value {
    Value::Struct(vec![
        Value::Int(sent.id),
        Value::Timestamp(time(sent.at)),
        Value::Int(sent.k1),
        Value::Text(["a", "b"][sent.k2 as usize].into()),
        Value::Int(sent.of),
        Value::Int(sent.v),
    ])
}

fn row_type() -> NqlType {
    let int = || primitive(&PrimitiveType::new("int"));
    let fields = vec![
        field("id", int()),
        field("ts", primitive(&PrimitiveType::new("timestamp"))),
        field("k1", int()),
        field("k2", primitive(&PrimitiveType::new("text"))),
        field("of", int()),
        field("v", int()),
    ];
    NqlType::structure(fields, false)
}

fn sent(rng: &mut Rng, scale: Scale, partitions: i64, count: i64) -> Vec<Sent> {
    let mut latest = vec![0; partitions as usize];
    (0..count)
        .map(|id| {
            let part = rng.below(partitions as u64) as i64;
            let clock = id * scale.step + rng.below(3) as i64 * scale.step;
            let at = match rng.below(12) {
                0 => clock - rng.below(30) as i64 * scale.step,
                1 => clock - rng.below(4) as i64 * scale.step,
                // Far ahead, for `max_ahead`.
                2 => clock + 500 * scale.step,
                // As late as a row may still be, or thereabouts.
                3 => latest[part as usize] - [0, 5, 20][rng.below(3) as usize] * scale.step,
                _ => clock,
            };
            latest[part as usize] = latest[part as usize].max(at.min(clock + 2 * scale.step));
            Sent {
                part,
                id,
                at,
                k1: rng.below(3) as i64,
                k2: rng.below(2) as i64,
                of: (id - rng.below(6) as i64).max(0),
                v: rng.below(5) as i64,
            }
        })
        .collect()
}

#[derive(Clone)]
struct Scripted {
    name: &'static str,
    rows: Arc<Vec<Sent>>,
    partitions: i64,
    seed: u64,
    /// What the facts take for now, in milliseconds after the start.
    clock: Arc<Mutex<i64>>,
    step: i64,
}

struct Reading {
    log: Scripted,
    at: usize,
    rng: Rng,
    declared: bool,
}

impl Commits for Reading {
    fn next(&mut self, _wait: Duration) -> Result<Commit> {
        std::thread::sleep(Duration::from_micros(100));
        let rows = &self.log.rows;
        let mut changes = Vec::new();
        if !self.declared {
            for part in 0..self.log.partitions {
                let rows = Vec::new();
                changes.push((0, TableChange::Append { part, rows }));
            }
            self.declared = true;
        }
        // Now and then nothing comes and time passes, so that a partition can
        // be quiet for long.
        let pause = self.rng.below(5) == 0;
        let count = if pause { 0 } else { 1 + self.rng.below(7) };
        let until = rows.len().min(self.at + count as usize);
        let mut latest = 0;
        for (offset, sent) in rows.iter().enumerate().take(until).skip(self.at) {
            latest = latest.max(sent.at.min(offset as i64 * self.log.step));
            let append = TableChange::Append {
                part: sent.part,
                rows: vec![(Id::index(offset), row(sent))],
            };
            changes.push((0, append));
        }
        self.at = until;
        {
            let mut clock = self.log.clock.lock().unwrap();
            let passed = if pause { 20 * self.log.step } else { 0 };
            *clock = (*clock + passed).max(latest);
        }
        let done = self.at == rows.len();
        Ok(Commit {
            changes,
            position: Some(Value::Int(self.at as i64)),
            time: None,
            caught_up: done || pause,
            ended: done,
        })
    }
}

impl Log for Scripted {
    fn open(&self, _: &[Wanted], _: Option<&Value>, _: &Run) -> Result<Box<dyn Commits>> {
        Ok(Box::new(Reading {
            log: self.clone(),
            at: 0,
            rng: Rng::new(self.seed),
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

/// One world: the logs, their facts and how a session is made of them.
struct World {
    scale: Scale,
    logs: Vec<Scripted>,
    /// Lateness, `max_ahead` and `idle` of each log, in steps.
    facts: Vec<(i64, Option<i64>, Option<i64>)>,
    directory: std::path::PathBuf,
}

fn world(seed: u64, step: i64) -> World {
    let mut rng = Rng::new(seed * 31 + 7);
    let scale = Scale { step };
    let logs = LOGS
        .iter()
        .enumerate()
        .map(|(at, name)| {
            let partitions = 1 + rng.below(3) as i64;
            let count = 10 + rng.below(50) as i64;
            Scripted {
                name,
                rows: Arc::new(sent(&mut rng, scale, partitions, count)),
                partitions,
                seed: seed * 3 + at as u64,
                clock: Arc::default(),
                step,
            }
        })
        .collect();
    let facts = LOGS
        .iter()
        .map(|_| {
            let lateness = [0, 0, 5, 20][rng.below(4) as usize];
            let ahead = (rng.below(3) == 0).then_some(100);
            let idle = (rng.below(3) == 0).then_some(15);
            (lateness, ahead, idle)
        })
        .collect();
    let directory = std::env::temp_dir().join(format!("nql-shapes-{}", std::process::id()));
    let directory = directory.join(format!("{seed}"));
    World {
        scale,
        logs,
        facts,
        directory,
    }
}

fn related(mut session: Session) -> Session {
    session
        .relate("orders", "pays", "payments", &[("k1", "k1"), ("k2", "k2")])
        .expect("a link of two keys");
    session
        .relate("payments", "lines", "items", &[("id", "of")])
        .expect("a second hop");
    session
}

impl World {
    /// The session that follows: each log with its facts.
    fn followed(&self) -> Session {
        let _ = std::fs::remove_dir_all(&self.directory);
        std::fs::create_dir_all(&self.directory).unwrap();
        let mut session = Session::new();
        for (log, &(lateness, ahead, idle)) in self.logs.iter().zip(&self.facts) {
            *log.clock.lock().unwrap() = 0;
            let millis = |steps: i64| format!("{}ms", steps * self.scale.step);
            let late = self.directory.join(log.name).display().to_string();
            let mut options = Options::new()
                .with("event_time", "ts")
                .with("lateness", millis(lateness))
                .with("late", late);
            if let Some(ahead) = ahead {
                options = options.with("max_ahead", millis(ahead));
            }
            if let Some(idle) = idle {
                options = options.with("idle", millis(idle));
            }
            let clock = log.clock.clone();
            let facts = Facts::take(&mut options).expect("facts");
            let facts = facts.with_clock(Arc::new(move || time(*clock.lock().unwrap())));
            let ty = nql::package::list(row_type());
            let source = facts.apply(Source::new(ty, log.clone())).expect("a source");
            session.bind(log.name, source);
        }
        related(session)
    }

    /// The session over the rows the facts kept, as `followed` set them aside.
    fn kept(&self) -> Session {
        let mut session = Session::new();
        for log in &self.logs {
            let aside = std::fs::read_to_string(self.directory.join(log.name)).unwrap_or_default();
            let aside: HashSet<i64> = aside
                .lines()
                .map(|line| {
                    let id = line.split("\"id\":").nth(1).expect("an id");
                    let id = id.split([',', '}']).next().expect("an id");
                    id.trim().parse().expect("a number")
                })
                .collect();
            let rows = log.rows.iter().filter(|sent| !aside.contains(&sent.id));
            let ty = nql::package::list(row_type());
            session.bind(
                log.name,
                Source::value(ty, Value::List(rows.map(row).collect())),
            );
        }
        related(session)
    }
}

/// A time `by` steps from `from`, as a query writes it.
fn moved(rng: &mut Rng, scale: Scale, from: &str, by: i64) -> String {
    let seconds = by * scale.step / 1000;
    match (scale.step >= 86_400_000, seconds) {
        (_, 0) if rng.below(2) == 0 => from.to_string(),
        (true, _) => format!("add_days({from}, {})", seconds / 86_400),
        _ if rng.below(3) == 0 => format!("add({from}, \"{seconds} seconds\")"),
        _ => format!("add_seconds({from}, {seconds})"),
    }
}

/// A bound of the found rows' `ts` by the time `t`, on both sides mostly.
fn bounds(rng: &mut Rng, scale: Scale, t: &str) -> String {
    let unit = rng.pick(&["10 seconds", "minute"]);
    let cut = scale.step < 86_400_000;
    let donor = |rng: &mut Rng, by: i64| match rng.below(5) {
        0 if cut => format!("truncate({}, \"{unit}\")", moved(rng, scale, t, by)),
        1 if !cut => {
            let unit = rng.pick(&["day", "week", "month"]);
            format!("truncate({}, \"{unit}\")", moved(rng, scale, t, by))
        }
        _ => moved(rng, scale, t, by),
    };
    let ahead = [-10, -3, 0, 0, 1, 5, 12][rng.below(7) as usize];
    let behind = [-3, 0, 0, 2, 10][rng.below(5) as usize];
    let under = rng.pick(&["<", "<="]);
    let over = rng.pick(&[">", ">="]);
    let top = donor(rng, ahead);
    let upper = match rng.below(6) {
        0 => format!("{top} {} ts", if under == "<" { ">" } else { ">=" }),
        1 => {
            let unit = if cut { unit } else { "week" };
            format!("truncate(ts, \"{unit}\") {under} {top}")
        }
        2 => format!("{} {under} {top}", moved(rng, scale, "ts", behind)),
        _ => format!("ts {under} {top}"),
    };
    match rng.below(5) {
        0 => upper,
        _ => format!("ts {over} {} and {upper}", donor(rng, -behind)),
    }
}

fn length(rng: &mut Rng, scale: Scale) -> &'static str {
    match scale.step {
        500 => rng.pick(&["2 seconds", "10 seconds", "second"]),
        1000 => rng.pick(&["10 seconds", "20 seconds", "minute"]),
        _ => rng.pick(&["day", "week", "month", "quarter"]),
    }
}

fn query(rng: &mut Rng, scale: Scale) -> String {
    let head = "o: id, t: ts, a: k1";
    let keys = rng.pick(&["of = o", "k1 = a", "of = o and k1 = a", "v = a"]);
    let other = rng.pick(&["payments", "payments", "orders", "items"]);
    let window = length(rng, scale);
    let low = rng.below(4);
    match rng.below(13) {
        0 => format!(
            "orders.{{{head}, m: sort({other}[{keys} and {}].id)}}",
            bounds(rng, scale, "t")
        ),
        1 => format!(
            "(orders.{{{head}, m: {other}[{keys} and {}]}})[count(m) {} {low}].{{o, t}}",
            bounds(rng, scale, "t"),
            rng.pick(&["=", ">", "<="]),
        ),
        2 => format!(
            "orders.{{{head}, m: count(pays[{}]), s: sum(pays[{}].v)}}",
            bounds(rng, scale, "t"),
            bounds(rng, scale, "t"),
        ),
        3 => format!(
            "orders.{{{head}, m: sort(flatten(pays[{}].(lines[{}].id)))}}",
            bounds(rng, scale, "t"),
            bounds(rng, scale, "t"),
        ),
        4 => format!(
            "(orders.{{{head}, p: pays[{}]}}.{{o, t, n: count(p), l: count(flatten(p.lines))}})[n > {low}]",
            bounds(rng, scale, "t"),
        ),
        5 => format!(
            "group(orders, by: {{w: truncate(ts, \"{window}\"), k1}}).{{w, k1, n: count(value), s: sum(value.v), m: max(value.ts)}}"
        ),
        6 => format!(
            "(group(orders{}, by: {{w: truncate(ts, \"{window}\")}}).{{w, n: count(value), l: min(value.v)}})[n > {low}]",
            rng.pick(&["", "[v > 1]", "[k2 = \"a\"]"]),
        ),
        7 => {
            let (size, every) = match scale.step {
                500 => (rng.pick(&["2 seconds", "5 seconds"]), rng.pick(&["1 second", "3 seconds"])),
                1000 => (rng.pick(&["10 seconds", "30 seconds"]), rng.pick(&["20 seconds", "7 seconds"])),
                _ => (rng.pick(&["2 days", "1 week"]), rng.pick(&["1 day", "3 days"])),
            };
            format!(
                "group(flatten(orders.(windows(ts, \"{size}\", \"{every}\").{{w: it, v: v}})), by: {{w}}).{{w, n: count(value), s: sum(value.v)}}"
            )
        }
        8 => format!(
            "group(orders.{{ts, {head}, m: {other}[{keys} and {}]}}, by: {{w: truncate(ts, \"{window}\")}}).{{w, n: count(value), c: sum(value.(count(m)))}}",
            bounds(rng, scale, "t")
        ),
        9 => format!(
            "group(flatten(orders.{{{head}, m: {other}[{keys} and {}]}}.m), by: {{w: truncate(ts, \"{window}\")}}).{{w, n: count(value)}}",
            bounds(rng, scale, "t")
        ),
        10 => {
            let gap = (1 + rng.below(4) as i64) * scale.step.max(1000) / 1000;
            format!(
                "flatten(group(orders, by: {{k1}}).(sessions(value, at: ts, gap: \"{gap} seconds\").{{k1, start, end, n: count(value), ids: sum(value.id)}}))"
            )
        }
        11 => format!(
            "orders.{{{head}, all: {other}[{keys}], near: {other}[{keys} and {}]}}.{{o, n: count(near)}}",
            bounds(rng, scale, "t")
        ),
        _ => format!("orders.{{{head}, m: {other}[{}].id}}", bounds(rng, scale, "t")),
    }
}

/// The rows as a multiset, exactly as they are written.
fn counted(value: Value) -> BTreeMap<String, usize> {
    let Value::List(rows) = value else {
        panic!("{value:?} is not rows");
    };
    let mut found = BTreeMap::new();
    for row in rows {
        *found.entry(format!("{row:?}")).or_insert(0) += 1;
    }
    found
}

/// What one query came to.
enum Outcome {
    Refused,
    Held { rows: usize, early: usize },
}

fn check(seed: u64) -> std::result::Result<Outcome, String> {
    let mut rng = Rng::new(seed);
    let step = [1000, 1000, 500, 86_400_000][rng.below(4) as usize];
    let world = world(seed, step);
    let query = query(&mut rng, world.scale);
    let said = |what: String| {
        format!(
            "seed {seed} step {step}ms facts {:?}\n  {query}\n  {what}",
            world.facts
        )
    };
    let session = world.followed();
    // What is refused is refused before anything runs.
    let followed = session
        .prepare(&query)
        .and_then(|prepared| Ok((prepared.follow_final(Run::new())?, prepared)));
    let (mut following, _prepared) = match followed {
        Ok(followed) => followed,
        Err(error) => {
            if std::env::var("NQL_SHAPES_REFUSED").is_ok() {
                println!("refused: {}\n  {query}", error.message);
            }
            return Ok(Outcome::Refused);
        }
    };
    let mut value = Held::Value(Value::Null);
    let mut early = 0;
    loop {
        let moved = following
            .next(Duration::from_millis(5))
            .map_err(|e| said(format!("ended: {}", e.message)))?;
        if let Some(error) = moved.error {
            return Err(said(format!("error: {}", error.message)));
        }
        if !moved.left_out.is_empty() {
            return Err(said(format!("left out: {:?}", moved.left_out)));
        }
        if let Some(change) = moved.change {
            value = apply(&value, &change).map_err(|e| said(e.to_string()))?;
        }
        if moved.ended {
            break;
        }
        if let Held::List(rows) = &value {
            early = rows.len();
        }
    }
    if following.left_out() > 0 {
        return Err(said(format!(
            "{} rows came too late for it",
            following.left_out()
        )));
    }
    let given = counted(value.to_value());
    let kept = world.kept();
    let single = kept.prepare(&query).and_then(|p| p.run());
    let single = counted(single.map_err(|e| said(format!("single run: {}", e.message)))?);
    let _ = std::fs::remove_dir_all(&world.directory);
    if given != single {
        let only = |a: &BTreeMap<String, usize>, b: &BTreeMap<String, usize>| {
            let found = a.iter().filter(|(row, n)| b.get(*row) != Some(n));
            found
                .take(3)
                .map(|(row, n)| format!("{n} of {row}"))
                .collect::<Vec<_>>()
        };
        return Err(said(format!(
            "given only {:?}\n  single only {:?}",
            only(&given, &single),
            only(&single, &given)
        )));
    }
    let rows = given.values().sum();
    Ok(Outcome::Held { rows, early })
}

#[test]
fn every_accepted_query_gives_the_rows_of_a_single_run() {
    let number = |name: &str| std::env::var(name).ok().and_then(|v| v.parse::<u64>().ok());
    let seeds = match number("NQL_SHAPE") {
        Some(seed) => seed..seed + 1,
        None => 1..number("NQL_SHAPES").unwrap_or(1500) + 1,
    };
    let (mut held, mut refused, mut rows, mut early) = (0, 0, 0, 0);
    let mut failures = Vec::new();
    for seed in seeds.clone() {
        match check(seed) {
            Ok(Outcome::Refused) => refused += 1,
            Ok(Outcome::Held { rows: n, early: e }) => {
                held += 1;
                rows += n;
                early += e;
            }
            Err(failure) => failures.push(failure),
        }
    }
    println!(
        "{held} accepted and equal, {} failed, {refused} refused; {rows} rows, {early} before the end",
        failures.len()
    );
    for failure in failures.iter().take(8) {
        println!("{failure}");
    }
    assert!(failures.is_empty());
    assert!(number("NQL_SHAPE").is_some() || held > (seeds.end - seeds.start) / 3);
}
