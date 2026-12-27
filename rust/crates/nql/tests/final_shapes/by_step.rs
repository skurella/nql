//! A closing view driven by hand: rows of logs in partitions, late ones left
//! out as the facts say, and the least watermark after each step. After every
//! step:
//! - every row given so far is a row of the single run over what came, and over
//!   what came with other rows that may still come, their times about the
//!   watermark;
//! - every row whose time, as `Until` claims it, has passed has been given;
//!
//! And at the end what was given is the single run, as a multiset. The state is
//! saved and loaded after every step of some seeds.

use std::collections::BTreeMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Arc;
use std::time::Duration;

use nql::change::{Change, Entry, Held, Key as Id};
use nql::maintain::{
    Closing, Finality, Passed, SourceChange, SourceId, Until, View, ViewOptions, Window,
};
use nql::package::prelude::*;
use nql::package::{Commit, Commits, Facts, Feed, Log, Names, TableChange, Wanted};
use nql::plan::builder::{Builder, Built};
use nql::plan::catalog::SchemaCatalog;
use nql::types::element::PrimitiveType;
use nql::types::time::Timestamp;

pub struct Rng(u64);
impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    pub fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 11) % n.max(1) as u64) as usize
    }
    pub fn pick<T: Copy>(&mut self, items: &[T]) -> T {
        items[self.below(items.len())]
    }
}

#[derive(Clone)]
struct Told {
    name: &'static str,
    parts: usize,
    /// What a read gives, by partition.
    read: Arc<std::sync::Mutex<Vec<Vec<Value>>>>,
}
struct NoLog;
impl Log for NoLog {
    fn open(&self, _: &[Wanted], _: Option<&Value>, _: &Run) -> Result<Box<dyn Commits>> {
        struct Nothing;
        impl Commits for Nothing {
            fn next(&mut self, _: Duration) -> Result<Commit> {
                Ok(Commit::default())
            }
        }
        Ok(Box::new(Nothing))
    }
    fn describe(&self) -> String {
        "by hand".into()
    }
}
impl Reader for Told {
    fn read(&self, _: &[nql::package::Key], _: &Request, _: &Run) -> Result<Batches> {
        let parts = self.read.lock().unwrap().clone().into_iter().enumerate();
        let batches = parts.map(|(part, rows)| Ok(Batch::of_partition(part as i64, rows)));
        Ok(Batches::new(batches.collect::<Vec<_>>().into_iter()))
    }
    fn describe(&self, _: &Request) -> String {
        "by hand".into()
    }
    fn arrives(&self) -> bool {
        true
    }
    fn feed(&self) -> Option<Feed> {
        Some(Feed {
            log: Arc::new(NoLog),
            table: self.name.to_string(),
            names: Names::Given,
            grows: self.parts == 1,
            appends: self.parts > 1,
        })
    }
}

fn named(name: &str) -> NqlType {
    primitive(&PrimitiveType::new(name))
}
fn row_fields() -> Vec<FieldDef> {
    let sub = NqlType::structure(
        vec![field("sku", named("int")), field("ts", named("timestamp"))],
        false,
    );
    vec![
        field("id", named("int")),
        field("ts", named("timestamp")),
        field("k", named("int")),
        field("q", optional(named("int"))),
        field("v", named("int")),
        field("s", named("text")),
        field("f", named("float")),
        field("lines", list(sub)),
        field("day", named("date")),
    ]
}

const START: i64 = 1_700_000_040;
/// Times are in half seconds.
fn at(half: i64) -> Timestamp {
    Timestamp {
        secs: START + half.div_euclid(2),
        nanos: (half.rem_euclid(2) * 500_000_000) as u32,
    }
}

fn row(rng: &mut Rng, id: i64, half: i64, step: i64) -> Value {
    let lines = (0..rng.below(3)).map(|n| {
        Value::Struct(vec![
            Value::Int(n as i64),
            Value::Timestamp(at(half - rng.below(30) as i64)),
        ])
    });
    let lines = lines.collect();
    let _ = step;
    Value::Struct(vec![
        Value::Int(id),
        Value::Timestamp(at(half)),
        Value::Int(rng.below(3) as i64),
        match rng.below(4) {
            0 => Value::Null,
            n => Value::Int(n as i64 - 1),
        },
        Value::Int(rng.pick(&[0, 0, 1, 1, 2, 3, 5])),
        Value::Text(rng.pick(&["a", "a\0", "a\0b", "", "b", "\0", "1"]).into()),
        Value::Float(rng.pick(&[
            0.0,
            -0.0,
            1.5,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
            2.0,
        ])),
        Value::List(lines),
        Value::Date((at(half).secs.div_euclid(86_400)) as i32),
    ])
}

pub struct Kind_ {
    name: &'static str,
    parts: usize,
    /// In half seconds.
    late: i64,
}

struct Hold {
    name: &'static str,
    late: i64,
    latest: Vec<Option<i64>>,
    offsets: Vec<usize>,
    read: Arc<std::sync::Mutex<Vec<Vec<Value>>>>,
    rows: Vec<Vec<Value>>,
    sent: Vec<(usize, i64, Id, Value)>,
    next: i64,
}

/// One reading of a log: a source of the view, as each has its own.
struct Reading {
    id: SourceId,
    of: usize,
    taken: usize,
    latest: Vec<Option<i64>>,
}

/// The log that a source of this name, a link's too, reads.
fn log_of(name: &str) -> &str {
    match name {
        "pays" | "pays2" => "payments",
        "same" | "order" => "orders",
        "goods" => "items",
        other => other,
    }
}

impl Hold {
    /// The row, where it is not late.
    fn take(&mut self, part: usize, half: i64, row: Value) -> Option<(Id, Value)> {
        if self.latest[part].is_some_and(|latest| half < latest - self.late) {
            return None;
        }
        self.latest[part] = self.latest[part].max(Some(half));
        self.offsets[part] += 1;
        let id = match self.latest.len() {
            1 => Id::index(self.offsets[part]),
            _ => Id::tuple(&[Id::index(part), Id::index(self.offsets[part])]),
        };
        self.rows[part].push(row.clone());
        self.sent.push((part, half, id.clone(), row.clone()));
        Some((id, row))
    }
}

pub struct World {
    catalog: SchemaCatalog,
    holds: Vec<Hold>,
}

fn names() -> Value {
    let rows = (0..3).map(|id| Value::Struct(vec![Value::Int(id), Value::Int(id * 10)]));
    Value::List(rows.collect())
}

impl World {
    pub fn new(kinds: &[Kind_]) -> World {
        let mut catalog = SchemaCatalog::new();
        let mut holds = Vec::new();
        let records: BTreeMap<&str, nql::package::Record> = kinds
            .iter()
            .map(|kind| {
                (
                    kind.name,
                    record(&format!("row of {}", kind.name), row_fields()),
                )
            })
            .collect();
        let mut sources: BTreeMap<&str, Source> = BTreeMap::new();
        for kind in kinds {
            let read: Arc<std::sync::Mutex<Vec<Vec<Value>>>> = Arc::default();
            let source = Source::new(
                list(records[kind.name].ty()),
                Told {
                    name: kind.name,
                    parts: kind.parts,
                    read: read.clone(),
                },
            );
            let mut options = Options::new()
                .with("event_time", "ts")
                .with("lateness", format!("{}ms", kind.late * 500));
            let source = Facts::take(&mut options).unwrap().apply(source).unwrap();
            sources.insert(kind.name, source.clone());
            catalog.register_source(kind.name, source);
            holds.push(Hold {
                name: kind.name,
                late: kind.late,
                latest: vec![None; kind.parts],
                offsets: vec![0; kind.parts],
                read,
                sent: Vec::new(),
                rows: vec![Vec::new(); kind.parts],
                next: 0,
            });
        }
        let ty = NqlType::structure(
            vec![field("id", named("int")), field("n", named("int"))],
            false,
        );
        catalog.register("names", list(ty), names());
        for (from, link, to, many, on) in [
            ("orders", "pays", "payments", true, vec![("k", "k")]),
            (
                "orders",
                "pays2",
                "payments",
                true,
                vec![("k", "k"), ("q", "q")],
            ),
            ("orders", "same", "orders", true, vec![("k", "k")]),
            ("payments", "goods", "items", true, vec![("k", "id")]),
            ("payments", "order", "orders", false, vec![("k", "id")]),
        ] {
            let ty = match many {
                true => sources[to].ty.clone(),
                false => optional(records[to].ty()),
            };
            records[from].relate(link, ty, &sources[to], &on);
        }
        World { catalog, holds }
    }

    fn build(&self, query: &str) -> std::result::Result<Built, String> {
        let ast = nql::syntax::parser::parse(query).map_err(|e| e.message)?;
        let functions = nql::stdlib::function_catalog();
        let types = nql::stdlib::types::type_catalog();
        Builder::new(&self.catalog, &functions, &types)
            .build(&ast)
            .map_err(|e| e.message)
    }

    /// The value of a run over `rows`, by source and partition, errors in it.
    fn single(&self, built: &Built, rows: &[Vec<Vec<Value>>]) -> Value {
        for (hold, rows) in self.holds.iter().zip(rows) {
            *hold.read.lock().unwrap() = rows.clone();
        }
        // Without errors: the batch executor.
        let run = nql::exec::Executor::new(&self.catalog).execute(&built.plan, built.root);
        if let Ok(value) = run {
            return value;
        }
        let options = ViewOptions {
            whole: true,
            moves: None,
            every_node: true,
        };
        let mut view =
            View::as_built(&built.plan, built.root, &self.catalog, options).expect("a view");
        view.step(Vec::new()).expect("a step");
        view.value().to_value()
    }

    fn rows(&self) -> Vec<Vec<Vec<Value>>> {
        self.holds.iter().map(|h| h.rows.clone()).collect()
    }
}

fn has_error(value: &Value) -> bool {
    match value {
        Value::Error(_) => true,
        Value::Struct(fields) => fields.iter().any(has_error),
        Value::List(items) => items.iter().any(has_error),
        _ => false,
    }
}

fn counted(value: &Value) -> std::result::Result<(BTreeMap<String, usize>, usize), String> {
    let Value::List(rows) = value else {
        return Err(format!("{value:?}"));
    };
    let (mut found, mut errors) = (BTreeMap::new(), 0);
    for row in rows.iter() {
        match has_error(row) {
            true => errors += 1,
            false => *found.entry(format!("{row:?}")).or_insert(0) += 1,
        }
    }
    Ok((found, errors))
}

struct Finals {
    closing: Closing,
    sources: Vec<(SourceId, String)>,
}

pub enum Made {
    Arrival,
    Refused(String),
}

fn finals(world: &World, built: &Built) -> std::result::Result<(Finals, Until), Made> {
    let options = ViewOptions {
        whole: false,
        moves: None,
        every_node: false,
    };
    let view = View::new(&built.plan, built.root, &world.catalog, options)
        .map_err(|e| Made::Refused(e.0))?;
    match view.finality() {
        Finality::Never(never) => Err(Made::Refused(never.why)),
        Finality::Arrival => Err(Made::Arrival),
        Finality::Watermark(until) => {
            let closing = View::closing(&built.plan, built.root, &world.catalog, until.clone());
            let mut closing = closing.map_err(|e| Made::Refused(e.0))?;
            closing.note_changes();
            let sources = closing
                .sources()
                .map(|s| (s.id, s.name.to_string()))
                .collect();
            Ok((Finals { closing, sources }, until))
        }
    }
}

type Saved = BTreeMap<(String, Vec<u8>), Vec<u8>>;

fn given_of(change: Option<Change>) -> Vec<Value> {
    match change {
        None => Vec::new(),
        Some(Change::Set(Held::List(rows))) => rows.values().map(Held::to_value).collect(),
        Some(Change::List(list)) => list
            .entries()
            .iter()
            .map(|(_, entry)| match entry {
                Entry::Insert { value, .. } => value.to_value(),
                other => panic!("final rows only come: {other:?}"),
            })
            .collect(),
        Some(other) => panic!("final rows only come: {other:?}"),
    }
}

fn less(a: &BTreeMap<String, usize>, b: &BTreeMap<String, usize>) -> Option<String> {
    a.iter()
        .find(|(row, n)| b.get(*row).copied().unwrap_or(0) < **n)
        .map(|(row, _)| row.clone())
}

#[derive(Default, Debug, Clone, Copy)]
pub struct Did {
    pub rows: usize,
    pub early: usize,
    pub most: usize,
    pub last: usize,
    /// The most that was kept, by quarter of the run.
    pub quarters: [usize; 4],
    pub errors: usize,
}

/// When a row that shows its anchor's time `t`, or its window's start `w`, is
/// claimed to be final; in half seconds.
fn claimed(until: &Until, ty: &NqlType, row: &Value) -> Option<i128> {
    let Kind::List(rows) = &ty.kind else {
        return None;
    };
    let record = rows.item.kind.as_struct()?;
    let Value::Struct(fields) = row else {
        return None;
    };
    let nanos = |name: &str| match &fields[record.field_index(name)?] {
        Value::Timestamp(t) => Some(i128::from(t.secs) * 1_000_000_000 + i128::from(t.nanos)),
        _ => None,
    };
    let ahead = until
        .matched
        .iter()
        .map(|m| m.ahead)
        .max()
        .unwrap_or(0)
        .max(0);
    if let Some(sessions) = until.sessions {
        return Some(nanos("end")? + sessions.gap + 1);
    }
    match until.groups {
        None => Some(nanos("t")? + ahead),
        Some((_, _, span, offset)) => {
            let start = nanos("w")?;
            let seconds = |l| match l {
                nql::types::time::Length::Seconds(s) => Some(i128::from(s) * 1_000_000_000),
                _ => None,
            };
            Some(
                ahead
                    + start
                    + match span {
                        Window::Instant => 1 - offset,
                        Window::Truncated(l) => seconds(l)?,
                        Window::Sliding { size, .. } => seconds(size)?,
                    },
            )
        }
    }
}

pub struct How {
    pub steps: usize,
    pub futures: usize,
    pub load: bool,
    /// Whether each step is checked; else only what is kept is looked at.
    pub check: bool,
}

pub fn run(query: &str, seed: u64, how: &How) -> std::result::Result<Did, String> {
    let mut rng = Rng::new(seed);
    let kinds: Vec<Kind_> = ["orders", "payments", "items"]
        .into_iter()
        .map(|name| Kind_ {
            name,
            parts: 1 + rng.below(3),
            late: rng.pick(&[0, 0, 10, 40]),
        })
        .collect();
    let mut world = World::new(&kinds);
    let built = world.build(query).map_err(|e| format!("build: {e}"))?;
    let (mut finals, until) = finals_of(&world, &built)?;
    let ty = built.plan.nodes[built.root.index()].output_type.clone();
    let mut log = String::new();
    let mut did = Did::default();
    let mut given: BTreeMap<String, usize> = BTreeMap::new();
    let mut errors = 0;
    let mut saved = Saved::new();
    let mut clock = 0i64;
    let mut readings: Vec<Reading> = Vec::new();
    let quiet = rng.below(8);
    let head = format!(
        "{query}\n  seed {seed} load {} kinds {:?}",
        how.load,
        kinds
            .iter()
            .map(|k| (k.name, k.parts, k.late))
            .collect::<Vec<_>>()
    );
    let result = catch_unwind(AssertUnwindSafe(|| -> std::result::Result<(), String> {
        for step in 0..=how.steps {
            let over = step == how.steps;
            clock += rng.below(12) as i64;
            let mut changes: Vec<(SourceId, SourceChange)> = Vec::new();
            if step == 0 {
                for (id, name) in &finals.sources {
                    let of = world.holds.iter().position(|h| h.name == log_of(name));
                    let Some(of) = of else { continue };
                    let latest = vec![None; world.holds[of].latest.len()];
                    readings.push(Reading {
                        id: *id,
                        of,
                        taken: 0,
                        latest,
                    });
                    changes.push((
                        *id,
                        SourceChange::Table(TableChange::Append {
                            part: 0,
                            rows: Vec::new(),
                        }),
                    ));
                }
            }
            for (index, hold) in world.holds.iter_mut().enumerate() {
                if !readings.iter().any(|r| r.of == index) || quiet == index && step % 5 != 0 {
                    continue;
                }
                for _ in 0..rng.pick(&[0, 1, 1, 2, 3, 6]) {
                    let part = rng.below(hold.latest.len());
                    let back = match rng.below(4) {
                        0 => hold.late,
                        1 => rng.below(hold.late as usize + 1) as i64,
                        _ => 0,
                    };
                    let half = clock.max(hold.latest[part].unwrap_or(0)) - back;
                    let row = row(&mut rng, hold.next % 9, half, 0);
                    hold.next += 1;
                    if let Some((_, row)) = hold.take(part, half, row) {
                        log += &format!("    {} {part}: {}\n", hold.name, shown(&row));
                    }
                }
            }
            // Each reading takes some of what its log has.
            for reading in &mut readings {
                let sent = &world.holds[reading.of].sent;
                let left = sent.len() - reading.taken;
                let more = match (over, rng.below(3)) {
                    (true, _) | (_, 0) => left,
                    (_, 1) => rng.below(left + 1),
                    _ => left.saturating_sub(1),
                };
                for (part, half, rid, row) in &sent[reading.taken..reading.taken + more] {
                    let latest = &mut reading.latest[*part];
                    *latest = (*latest).max(Some(*half));
                    let rows = vec![(rid.clone(), row.clone())];
                    changes.push((
                        reading.id,
                        SourceChange::Table(TableChange::Append {
                            part: *part as i64,
                            rows,
                        }),
                    ));
                }
                reading.taken += more;
                log += &format!(
                    "    {:?} at {} of {}\n",
                    reading.id, reading.taken, world.holds[reading.of].name
                );
            }
            let marks = readings.iter().map(|r| {
                let least = r.latest.iter().copied().min().flatten();
                least.map(|l| l - world.holds[r.of].late)
            });
            let mark = marks.min().flatten();
            let passed = match (over, mark) {
                (true, _) => Passed::Everything,
                (_, None) => Passed::Nothing,
                (_, Some(half)) => Passed::Time(at(half)),
            };
            log += &format!("  step {step} watermark {mark:?} over {over}\n");
            let change = finals.closing.step(changes, passed);
            let change = match change {
                Ok(change) => change,
                Err(e) => {
                    // The list itself is an error in a single run as well.
                    let single = world.single(&built, &world.rows());
                    return match counted(&single) {
                        Err(_) => Ok(()),
                        Ok(_) => Err(format!("ended: {}", e.0)),
                    };
                }
            };
            errors += finals.closing.take_errors().len();
            for row in given_of(change) {
                log += &format!("    -> {}\n", shown(&row));
                *given.entry(format!("{row:?}")).or_insert(0) += 1;
                did.rows += 1;
                did.early += usize::from(!over);
            }
            did.last = finals.closing.kept();
            did.most = did.most.max(did.last);
            let part = &mut did.quarters[(step * 4 / how.steps).min(3)];
            *part = (*part).max(if over { 0 } else { did.last });
            if !how.check {
                continue;
            }

            // What came, and what came with a future of its own.
            let single = world.single(&built, &world.rows());
            let (now, failed) = match counted(&single) {
                Ok(found) => found,
                // A predicate's error is its row's in final rows, by design.
                Err(_) if errors > 0 || !over => {
                    did.errors += 1;
                    continue;
                }
                Err(e) => return Err(format!("the single run is an error, the view is not: {e}")),
            };
            if let Some(row) = less(&given, &now) {
                return Err(format!(
                    "given, and not in a single run now: {row}\n  single {}",
                    shown(&single)
                ));
            }
            if over {
                if now != given {
                    return Err(format!("never given: {:?}", less(&now, &given)));
                }
                if failed != errors {
                    return Err(format!(
                        "{errors} rows left out for errors, a single run has {failed}"
                    ));
                }
                did.errors = failed;
                if finals.closing.late() > 0 {
                    return Err(format!(
                        "{} rows late, though none is",
                        finals.closing.late()
                    ));
                }
                break;
            }
            let all = readings
                .iter()
                .all(|r| r.taken == world.holds[r.of].sent.len());
            if let (Some(mark), Value::List(rows)) = (mark, &single) {
                let t = at(mark);
                let mark = i128::from(t.secs) * 1_000_000_000 + i128::from(t.nanos);
                for row in rows.iter().filter(|row| !has_error(row)) {
                    if claimed(&until, &ty, row).is_some_and(|c| c < mark || c == mark && all)
                        && !given.contains_key(&format!("{row:?}"))
                    {
                        return Err(format!(
                            "its time has passed and it is not given: {}",
                            shown(row)
                        ));
                    }
                }
            }
            for _ in 0..how.futures {
                let mut rows = Vec::new();
                for hold in &world.holds {
                    let mut all = hold.rows.clone();
                    let mut more: Vec<(i64, usize)> = (0..rng.below(4))
                        .map(|_| {
                            let part = rng.below(hold.latest.len());
                            let low = hold.latest[part].map_or(0, |l| l - hold.late);
                            (low + rng.pick(&[0, 0, 1, 2, 5, 10, 20, 40, 80]), part)
                        })
                        .collect();
                    more.sort();
                    for (half, part) in more {
                        let id = rng.below(9) as i64;
                        all[part].push(row(&mut rng, id, half, 0));
                    }
                    rows.push(all);
                }
                let single = world.single(&built, &rows);
                let Ok((future, _)) = counted(&single) else {
                    continue;
                };
                if let Some(row) = less(&given, &future) {
                    return Err(format!("given, and not in a run with rows that can still come: {row}\n  over {:?}\n  single {}",
                        rows.iter().map(|r| r.iter().map(|r| shown(&Value::List(r.clone().into()))).collect::<Vec<_>>()).collect::<Vec<_>>(), shown(&single)));
                }
            }
            if how.load {
                for entry in finals.closing.changes() {
                    match entry.value {
                        Some(value) => saved.insert((entry.node, entry.key), value),
                        None => saved.remove(&(entry.node, entry.key)),
                    };
                }
                (finals, _) = finals_of(&world, &built)?;
                let entries = saved
                    .iter()
                    .map(|((n, k), v)| (n.clone(), k.clone(), v.clone()))
                    .collect();
                finals
                    .closing
                    .load(entries)
                    .map_err(|e| format!("load: {}", e.0))?;
                finals.closing.note_changes();
            }
        }
        Ok(())
    }));
    let result = match result {
        Ok(result) => result,
        Err(e) => {
            let what = e
                .downcast_ref::<String>()
                .cloned()
                .or(e.downcast_ref::<&str>().map(|s| s.to_string()));
            Err(format!("panic: {}", what.unwrap_or_default()))
        }
    };
    result.map(|()| did).map_err(|e| {
        format!(
            "{head}\n{}\n  {e}",
            if std::env::var("NQL_LOG").is_ok() {
                log
            } else {
                String::new()
            }
        )
    })
}

/// Whether the view of `query` has a match that takes the bounds of the filter
/// that reads it.
pub fn takes_bounds(query: &str) -> bool {
    let one = |name| Kind_ {
        name,
        parts: 1,
        late: 0,
    };
    let world = World::new(&["orders", "payments", "items"].map(one));
    let built = world.build(query).expect("a query");
    let options = ViewOptions {
        whole: false,
        moves: None,
        every_node: false,
    };
    let view = View::new(&built.plan, built.root, &world.catalog, options).expect("a view");
    view.plan_text().contains(" within ")
}

/// What `run` says of a query whose rows are final as they come.
pub const ARRIVAL: &str = "refused: arrival";

fn finals_of(world: &World, built: &Built) -> std::result::Result<(Finals, Until), String> {
    finals(world, built).map_err(|made| match made {
        Made::Arrival => ARRIVAL.to_string(),
        Made::Refused(why) => format!("refused: {why}"),
    })
}

fn shown(value: &Value) -> String {
    match value {
        Value::Struct(f) => format!("({})", f.iter().map(shown).collect::<Vec<_>>().join(", ")),
        Value::List(f) => format!("[{}]", f.iter().map(shown).collect::<Vec<_>>().join(", ")),
        Value::Int(n) => n.to_string(),
        Value::Timestamp(t) => format!("@{}", (t.secs - START) as f64 + f64::from(t.nanos) / 1e9),
        other => format!("{other:?}"),
    }
}

/// Follows a query whose rows are given as they come, and compares what was
/// given with a single run after every step. The logs are of one partition.
pub fn arrives(query: &str, seeds: std::ops::Range<u64>) -> std::result::Result<Did, String> {
    let mut did = Did::default();
    for seed in seeds {
        let mut rng = Rng::new(seed);
        let kinds = ["orders", "payments", "items"].map(|name| Kind_ {
            name,
            parts: 1,
            late: 40,
        });
        let mut world = World::new(&kinds);
        let built = world.build(query).map_err(|e| format!("build: {e}"))?;
        let options = ViewOptions {
            whole: false,
            moves: None,
            every_node: false,
        };
        let mut view =
            View::new(&built.plan, built.root, &world.catalog, options).map_err(|e| e.0)?;
        match view.finality() {
            Finality::Arrival => {}
            Finality::Never(never) => return Err(format!("refused: {}", never.why)),
            Finality::Watermark(_) => return Err("refused: by watermarks".into()),
        }
        view.errors_by_row();
        let ids: Vec<(SourceId, String)> =
            view.sources().map(|s| (s.id, s.name.to_string())).collect();
        let mut given: BTreeMap<String, usize> = BTreeMap::new();
        let mut errors = 0;
        for step in 0..12 {
            let mut changes = Vec::new();
            for (id, name) in &ids {
                let Some(hold) = world.holds.iter_mut().find(|h| h.name == log_of(name)) else {
                    continue;
                };
                let mut rows = Vec::new();
                for _ in 0..rng.below(4) + usize::from(step == 0) {
                    let new = row(&mut rng, hold.next % 9, hold.next, 0);
                    hold.next += 1;
                    let half = hold.next;
                    rows.extend(hold.take(0, half, new));
                }
                changes.push((
                    *id,
                    SourceChange::Table(TableChange::Append { part: 0, rows }),
                ));
            }
            let stepped = view.step(changes).map_err(|e| e.0)?;
            if stepped.error.is_some() {
                break;
            }
            if let Some(Change::List(list)) = &stepped.change {
                let entries = list.entries().iter();
                if let Some((_, entry)) = entries
                    .clone()
                    .find(|(_, e)| !matches!(e, Entry::Insert { .. }))
                {
                    return Err(format!(
                        "{query}\n  seed {seed} step {step}: a row given changes: {entry:?}"
                    ));
                }
            }
            for row in given_of(stepped.change) {
                if has_error(&row) {
                    errors += 1;
                    continue;
                }
                *given.entry(format!("{row:?}")).or_insert(0) += 1;
                did.rows += 1;
                did.early += 1;
            }
            let (now, failed) = match counted(&world.single(&built, &world.rows())) {
                Ok(found) => found,
                // A predicate's error is its row's in final rows, by design.
                Err(_) if errors > 0 => continue,
                Err(e) => {
                    return Err(format!(
                        "{query}\n  the single run is an error, the view is not: {e}"
                    ))
                }
            };
            if now != given || failed != errors {
                return Err(format!("{query}\n  seed {seed} step {step}: given and not there {:?}, there and not given {:?}", less(&given, &now), less(&now, &given)));
            }
        }
        did.errors += errors;
    }
    Ok(did)
}
