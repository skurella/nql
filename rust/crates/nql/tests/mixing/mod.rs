//! Sources that change in different ways at once, and a view over them taken
//! through random steps: a step brings several changes, rows of several
//! partitions, or one row alone, and the result is compared with a single run
//! as it is written. A third of the runs are saved and loaded at every step.

pub mod generate;
pub mod list;

use std::collections::BTreeMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use nql::change::{apply, Change, Entry, Held, Key as Id};
use nql::exec::Executor;
use nql::maintain::{approximately, SourceChange, SourceId, View, ViewOptions};
use nql::package::prelude::*;
use nql::package::Facts;
use nql::plan::builder::{Builder, Built};
use nql::plan::catalog::SchemaCatalog;
use nql::types::decimal::Decimal;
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
        (self.0 % n.max(1) as u64) as usize
    }
    pub fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }
    pub fn pick<'t, T>(&mut self, items: &'t [T]) -> &'t T {
        &items[self.below(items.len())]
    }
}

pub fn setting(name: &str, default: u64) -> u64 {
    let value = std::env::var(name).ok();
    value.and_then(|v| v.parse().ok()).unwrap_or(default)
}

// --- The sources -------------------------------------------------------------

/// How a source changes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SourceKind {
    /// Rows come in this many partitions; the lateness, in seconds.
    Log {
        parts: i64,
        late: i64,
    },
    /// Rows of a key come, change and go.
    Table,
    /// One value that is replaced.
    Value,
    Still,
}

/// The rows of a source, by their partitions.
type Partitions = Arc<Mutex<Vec<(i64, Vec<Value>)>>>;

#[derive(Clone)]
struct Told(&'static str, SourceKind, Arc<dyn Log>, Partitions);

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
        // Each partition by itself, as facts judge lateness in it.
        let parts = self.3.lock().unwrap().clone().into_iter();
        let batches = parts.map(|(part, rows)| Ok(Batch::of_partition(part, rows)));
        Ok(Batches::new(batches.collect::<Vec<_>>().into_iter()))
    }
    fn describe(&self, _: &Request) -> String {
        "by hand".into()
    }
    fn arrives(&self) -> bool {
        matches!(self.1, SourceKind::Log { .. })
    }
    fn feed(&self) -> Option<Feed> {
        let feed = |names, grows, appends| Feed {
            log: self.2.clone(),
            table: self.0.to_string(),
            names,
            grows,
            appends,
        };
        match self.1 {
            SourceKind::Log { parts, .. } => Some(feed(Names::Given, parts == 1, parts > 1)),
            SourceKind::Table => Some(feed(Names::Fields(vec!["id".into()]), false, false)),
            SourceKind::Value => Some(feed(Names::Given, false, false)),
            SourceKind::Still => None,
        }
    }
}

fn int() -> NqlType {
    primitive(&PrimitiveType::new("int"))
}
fn text() -> NqlType {
    primitive(&PrimitiveType::new("text"))
}
fn named(name: &str) -> NqlType {
    primitive(&PrimitiveType::new(name))
}

/// `struct(id: int, ts: timestamp, v: int, k: int?, d: decimal, f: float,
/// s: text, xs: list(int))`.
fn row_type() -> NqlType {
    NqlType::structure(row_fields(), false)
}

fn row_fields() -> Vec<FieldDef> {
    vec![
        field("id", int()),
        field("ts", named("timestamp")),
        field("v", int()),
        field("k", optional(int())),
        field("d", named("decimal")),
        field("f", named("float")),
        field("tx", text()),
        field("xs", list(int())),
    ]
}

const START: i64 = 1_700_000_040;

pub fn at(secs: i64) -> Timestamp {
    Timestamp {
        secs: START + secs,
        nanos: 0,
    }
}

pub fn decimal(coefficient: i128, scale: u32) -> Value {
    Value::Decimal(Decimal::from_parts(coefficient, scale).unwrap())
}

/// A row of the time `secs`.
pub fn row(rng: &mut Rng, id: i64, secs: i64) -> Value {
    let v = *rng.pick(&[0, 1, 1, 2, 2, 3, 5]);
    let k = match rng.below(4) {
        0 => Value::Null,
        _ => Value::Int(rng.below(3) as i64),
    };
    let d = rng.pick(&[
        (10, 1),
        (100, 2),
        (1, 0),
        (25, 1),
        (250, 2),
        (0, 0),
        (0, 2),
        (-1, 0),
    ]);
    let f = *rng.pick(&[0.0, -0.0, 1.5, f64::NAN, 2.0, f64::INFINITY, -1.0]);
    let s = *rng.pick(&["a", "a\0", "a\0b", "", "b", "1", "2", "\0"]);
    let xs = (0..rng.below(4)).map(|_| Value::Int(rng.below(4) as i64));
    Value::Struct(vec![
        Value::Int(id),
        Value::Timestamp(at(secs)),
        Value::Int(v),
        k,
        decimal(d.0, d.1),
        Value::Float(f),
        Value::Text(s.into()),
        Value::List(xs.collect()),
    ])
}

fn time_of(row: &Value) -> i64 {
    match row {
        Value::Struct(fields) => match fields[1] {
            Value::Timestamp(t) => t.secs - START,
            _ => panic!("no time"),
        },
        _ => panic!("no row"),
    }
}

/// One source as the test holds it.
pub struct Holding {
    pub name: &'static str,
    pub kind: SourceKind,
    pub ty: NqlType,
    /// A log's or a table's rows by id.
    pub rows: BTreeMap<Id, Value>,
    value: Value,
    /// Per partition, its next offset and its latest time.
    offsets: Vec<(usize, Option<i64>)>,
    next_id: i64,
    part_of: BTreeMap<Id, i64>,
    /// What a reader gives, of a source that stays as it is.
    read: Partitions,
}

impl Holding {
    fn new(name: &'static str, kind: SourceKind) -> Holding {
        let ty = match kind {
            SourceKind::Value => match name {
                "now" => named("timestamp"),
                _ => int(),
            },
            _ => list(row_type()),
        };
        let parts = match kind {
            SourceKind::Log { parts, .. } => parts,
            _ => 0,
        };
        Holding {
            name,
            kind,
            ty,
            rows: BTreeMap::new(),
            value: Value::Null,
            offsets: vec![(0, None); parts as usize],
            next_id: 0,
            part_of: BTreeMap::new(),
            read: Arc::default(),
        }
    }

    fn by_partition(&self) -> Vec<(i64, Vec<Value>)> {
        let mut parts: BTreeMap<i64, Vec<Value>> = BTreeMap::new();
        for (id, row) in &self.rows {
            let part = self.part_of.get(id).copied().unwrap_or(0);
            parts.entry(part).or_default().push(row.clone());
        }
        parts.into_iter().collect()
    }

    pub fn now(&self) -> Value {
        // The database holds no field of its own.
        if self.name == "db" {
            return Value::Struct(Vec::new());
        }
        match self.kind {
            SourceKind::Value => self.value.clone(),
            _ => Value::List(self.rows.values().cloned().collect()),
        }
    }

    /// The rows of `sent`, each of a partition, that are not late, as a change.
    pub fn append(&mut self, sent: Vec<(usize, Value)>) -> Vec<TableChange> {
        let SourceKind::Log { late, parts } = self.kind else {
            panic!("rows of no log");
        };
        let mut out: Vec<TableChange> = Vec::new();
        for (part, row) in sent {
            let (offset, latest) = &mut self.offsets[part];
            *offset += 1;
            let time = time_of(&row);
            if latest.is_some_and(|latest| time < latest - late) {
                continue;
            }
            *latest = (*latest).max(Some(time));
            let id = match parts {
                1 => Id::index(*offset),
                _ => Id::tuple(&[Id::index(part), Id::index(*offset)]),
            };
            self.rows.insert(id.clone(), row.clone());
            self.part_of.insert(id.clone(), part as i64);
            match out.last_mut() {
                Some(TableChange::Append { part: last, rows }) if *last == part as i64 => {
                    rows.push((id, row));
                }
                _ => out.push(TableChange::Append {
                    part: part as i64,
                    rows: vec![(id, row)],
                }),
            }
        }
        out
    }

    /// Something that happens to it; empty: nothing.
    pub fn change(&mut self, rng: &mut Rng, clock: i64) -> Vec<SourceChange> {
        let table = |changes: Vec<TableChange>| {
            let changes = changes.into_iter();
            changes.map(SourceChange::Table).collect::<Vec<_>>()
        };
        match self.kind {
            SourceKind::Still => Vec::new(),
            SourceKind::Log { parts, .. } => {
                let count = *rng.pick(&[0, 1, 1, 2, 3, 3, 12]);
                let sent = (0..count).map(|_| {
                    self.next_id += 1;
                    let time = clock - (rng.below(5) * rng.below(5)) as i64 * 5;
                    let part = rng.below(parts as usize);
                    (part, row(rng, self.next_id % 7, time))
                });
                let sent = sent.collect();
                table(self.append(sent))
            }
            SourceKind::Value => {
                self.value = match self.name {
                    "now" => Value::Timestamp(at(clock)),
                    "w" => {
                        let rows = (0..rng.below(5) as i64).map(|id| row(rng, id, clock));
                        Value::Struct(vec![Value::List(rows.collect())])
                    }
                    _ => Value::Int(rng.below(6) as i64),
                };
                let set = Change::Set(Held::new(self.value.clone(), &self.ty));
                table(vec![TableChange::Change(set)])
            }
            SourceKind::Table => {
                let mut changes = Vec::new();
                for _ in 0..1 + rng.below(3) {
                    let id = rng.below(5) as i64;
                    let key = Id::of_value(&Value::Int(id));
                    let back = (rng.below(5) * rng.below(4)) as i64 * 5;
                    let new = row(rng, id, clock - back);
                    match (self.rows.get(&key).cloned(), rng.below(3)) {
                        (None, _) => {
                            self.rows.insert(key, new.clone());
                            changes.push(RowChange::Insert(new));
                        }
                        (Some(old), 0) => {
                            self.rows.remove(&key);
                            changes.push(RowChange::Delete(old));
                        }
                        (Some(old), 1) if rng.one_in(3) => {
                            // The key itself changes.
                            let to = rng.below(5) as i64;
                            let other = Id::of_value(&Value::Int(to));
                            if to != id && !self.rows.contains_key(&other) {
                                let moved = row(rng, to, clock);
                                self.rows.remove(&key);
                                self.rows.insert(other, moved.clone());
                                changes.push(RowChange::Update {
                                    before: Some(old),
                                    after: moved,
                                    unchanged: Vec::new(),
                                });
                            }
                        }
                        (Some(old), _) => {
                            self.rows.insert(key, new.clone());
                            changes.push(RowChange::Update {
                                before: Some(old),
                                after: new,
                                unchanged: Vec::new(),
                            });
                        }
                    }
                }
                let mut all = vec![TableChange::Rows(changes)];
                if rng.one_in(12) {
                    // All go, and some come back in the same step.
                    self.rows.clear();
                    all.push(TableChange::Clear);
                    if rng.one_in(2) {
                        let id = rng.below(5) as i64;
                        let new = row(rng, id, clock);
                        self.rows.insert(Id::of_value(&Value::Int(id)), new.clone());
                        all.push(TableChange::Rows(vec![RowChange::Insert(new)]));
                    }
                }
                table(all)
            }
        }
    }
}

pub struct World {
    pub catalog: SchemaCatalog,
    pub holds: Vec<Holding>,
}

impl World {
    pub fn new(kinds: &[(&'static str, SourceKind)]) -> World {
        let mut catalog = SchemaCatalog::new();
        let mut holds = Vec::new();
        let records: BTreeMap<&str, nql::package::Record> = kinds
            .iter()
            .map(|(name, _)| (*name, record(&format!("row of {name}"), row_fields())))
            .collect();
        let mut sources: BTreeMap<&str, Source> = BTreeMap::new();
        let o_read: Partitions = Arc::default();
        for &(name, kind) in kinds {
            let mut hold = Holding::new(name, kind);
            if kind != SourceKind::Value {
                hold.ty = list(records[name].ty());
            }
            let log: Arc<dyn Log> = Arc::new(NoLog);
            // The database is one struct, whose table `o` is a link: read as a
            // field of it, and so for each row where it is.
            if name == "db" {
                let database = record("database", Vec::new());
                let told = Told("o", SourceKind::Table, log, o_read.clone());
                database.link("o", list(records["o"].ty()), &[], told);
                hold.ty = database.ty();
                catalog.register("db", hold.ty.clone(), hold.now());
                holds.push(hold);
                continue;
            }
            if name == "o" {
                hold.read = o_read.clone();
                holds.push(hold);
                continue;
            }
            if name == "w" {
                let rows = field("rows", list(records[name].ty()));
                hold.ty = NqlType::structure(vec![rows], false);
            }
            let mut source = Source::new(hold.ty.clone(), Told(name, kind, log, hold.read.clone()));
            if let SourceKind::Log { late, .. } = kind {
                let mut options = Options::new()
                    .with("event_time", "ts")
                    .with("lateness", format!("{late}s"));
                source = Facts::take(&mut options).unwrap().apply(source).unwrap();
            }
            sources.insert(name, source.clone());
            catalog.register_source(name, source);
            holds.push(hold);
        }
        // Links between the log and the table, and to what stays.
        for (from, link, to, many, on) in [
            ("a", "who", "u", false, ("id", "id")),
            ("a", "same", "s", false, ("id", "id")),
            ("u", "clicks", "a", true, ("id", "v")),
            ("a", "b_rows", "b", true, ("id", "id")),
        ] {
            let (Some(record), Some(source)) = (records.get(from), sources.get(to)) else {
                continue;
            };
            let ty = match many {
                true => source.ty.clone(),
                false => optional(records[to].ty()),
            };
            record.relate(link, ty, source, &[on]);
        }
        World { catalog, holds }
    }

    fn values(&self) -> SchemaCatalog {
        let mut catalog = self.catalog.clone();
        for hold in &self.holds {
            catalog.register(hold.name, hold.ty.clone(), hold.now());
        }
        catalog
    }

    pub fn build(&self, query: &str) -> std::result::Result<Built, String> {
        let ast = nql::syntax::parser::parse(query).map_err(|e| e.message)?;
        let functions = nql::stdlib::function_catalog();
        let types = nql::stdlib::types::type_catalog();
        Builder::new(&self.catalog, &functions, &types)
            .build(&ast)
            .map_err(|e| e.message)
    }

    pub fn single(&self, built: &Built) -> std::result::Result<Value, String> {
        for hold in &self.holds {
            *hold.read.lock().unwrap() = hold.by_partition();
        }
        let catalog = self.values();
        let result = Executor::new(&catalog).execute(&built.plan, built.root);
        result.map_err(|e| e.0)
    }

    pub fn starts(&mut self, rng: &mut Rng) {
        for hold in &mut self.holds {
            match hold.kind {
                SourceKind::Value => {
                    hold.change(rng, 0);
                }
                SourceKind::Still | SourceKind::Table if hold.name != "db" => {
                    for id in 0..rng.below(5) as i64 {
                        let key = Id::of_value(&Value::Int(id));
                        let new = row(rng, id, 0);
                        hold.rows.insert(key, new);
                    }
                    *hold.read.lock().unwrap() = hold.by_partition();
                }
                SourceKind::Still | SourceKind::Table => {}
                SourceKind::Log { .. } => {}
            }
        }
    }
}

/// The same value, written the same: a decimal's scale and a zero's sign too.
pub fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Decimal(a), Value::Decimal(b)) => {
            (a.coefficient(), a.scale()) == (b.coefficient(), b.scale())
        }
        (Value::Float(x), Value::Float(y)) => {
            let finite = x.is_finite() && y.is_finite();
            let same = finite && approximately(a, b) || x == y || x.is_nan() && y.is_nan();
            same && (*x != 0.0 || x.to_bits() == y.to_bits())
        }
        (Value::Struct(a), Value::Struct(b)) | (Value::List(a), Value::List(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b))
        }
        _ => approximately(a, b),
    }
}

/// Plain text of a value.
pub fn shown(value: &Value) -> String {
    match value {
        Value::Null => "null".into(),
        Value::Int(n) => n.to_string(),
        Value::Float(x) => format!("{x:?}"),
        Value::Bool(b) => b.to_string(),
        Value::Decimal(d) => format!("{}e-{}", d.coefficient(), d.scale()),
        Value::Text(t) => format!("{t:?}"),
        Value::Timestamp(t) => format!("t{}", t.secs - START),
        Value::Struct(fields) => {
            let fields: Vec<String> = fields.iter().map(shown).collect();
            format!("({})", fields.join(", "))
        }
        Value::List(items) => {
            let items: Vec<String> = items.iter().map(shown).collect();
            format!("[{}]", items.join(", "))
        }
        other => format!("{other:?}"),
    }
}

fn shown_changes(changes: &[(String, SourceChange)]) -> String {
    let mut out = String::new();
    for (name, change) in changes {
        match change {
            SourceChange::Table(TableChange::Append { part, rows }) => {
                for (_, row) in rows {
                    out += &format!("    {name}[{part}] + {}\n", shown(row));
                }
            }
            SourceChange::Table(TableChange::Change(Change::Set(value))) => {
                out += &format!("    {name} := {}\n", shown(&value.to_value()));
            }
            SourceChange::Table(TableChange::Rows(rows)) => {
                for row in rows {
                    out += &match row {
                        RowChange::Insert(row) => format!("    {name} + {}\n", shown(row)),
                        RowChange::Delete(row) => format!("    {name} - {}\n", shown(row)),
                        RowChange::Update { after, .. } => {
                            format!("    {name} ~ {}\n", shown(after))
                        }
                        other => format!("    {name} {other:?}\n"),
                    };
                }
            }
            SourceChange::Value(value) => {
                out += &format!("    {name} = {}\n", shown(&value.to_value()));
            }
            other => out += &format!("    {name} {other:?}\n"),
        }
    }
    out
}

fn guarded(
    run: impl FnOnce() -> std::result::Result<(), String>,
) -> std::result::Result<(), String> {
    match catch_unwind(AssertUnwindSafe(run)) {
        Ok(result) => result,
        Err(panic) => {
            let message = panic.downcast_ref::<String>().cloned();
            let message = message.or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()));
            Err(format!("panic: {}", message.unwrap_or_default()))
        }
    }
}

// --- Kept current ------------------------------------------------------------

/// The name the test knows a source by, which one read through a link has not.
pub fn name_of(source: &nql::maintain::SourceInfo<'_>) -> String {
    match source.feed {
        Some(feed) => feed.table.clone(),
        None if source.name == "same" => "s".into(),
        None => source.name.to_string(),
    }
}

pub static STEPS: AtomicUsize = AtomicUsize::new(0);
pub static ERRORS: AtomicUsize = AtomicUsize::new(0);

pub type Saved = BTreeMap<(String, Vec<u8>), Vec<u8>>;

pub fn save(saved: &mut Saved, entries: Vec<nql::maintain::Entry>) {
    for entry in entries {
        let at = (entry.node, entry.key);
        match entry.value {
            Some(value) => saved.insert(at, value),
            None => saved.remove(&at),
        };
    }
}

pub fn stored(saved: &Saved) -> Vec<(String, Vec<u8>, Vec<u8>)> {
    let entries = saved.iter();
    entries
        .map(|((node, key), value)| (node.clone(), key.clone(), value.clone()))
        .collect()
}

/// `query` over sources of these kinds, through random steps; `load`: made anew
/// from its save after every step.
pub fn current(
    kinds: &[(&'static str, SourceKind)],
    query: &str,
    seed: u64,
    steps: usize,
    load: bool,
) -> std::result::Result<bool, String> {
    let mut rng = Rng::new(seed);
    let mut world = World::new(kinds);
    let built = world.build(query)?;
    let options = ViewOptions {
        whole: rng.one_in(4),
        moves: None,
        every_node: false,
    };
    let mut log = String::new();
    let mut bulk = false;
    let result = guarded(|| {
        let new = || View::new(&built.plan, built.root, &world.catalog, options);
        let mut view = new().map_err(|e| e.0)?;
        bulk = view.takes_columns();
        let as_rows = !options.whole
            && seed % 5 == 4
            && view.rows_only_come()
            && !built.plan.ty(built.root).optional;
        if as_rows {
            view.give_rows();
        }
        view.note_changes();
        let mut passed_on: Vec<Value> = Vec::new();
        let sources: Vec<(SourceId, String)> =
            view.sources().map(|s| (s.id, name_of(&s))).collect();
        let catalog = world.catalog.clone();
        let mut saved = Saved::new();
        let mut result = Held::Value(Value::Null);
        let mut clock = 0;
        world.starts(&mut rng);
        for step in 0..=steps {
            clock += rng.below(5) as i64 * 5;
            let mut changes: Vec<(SourceId, SourceChange)> = Vec::new();
            for (id, name) in &sources {
                let hold = world.holds.iter_mut().find(|h| h.name == name).unwrap();
                if step == 0 {
                    let first = match hold.kind {
                        SourceKind::Log { .. } => {
                            let none = TableChange::Append {
                                part: 0,
                                rows: Vec::new(),
                            };
                            let mut first = vec![SourceChange::Table(none)];
                            if rng.one_in(2) {
                                first.extend(hold.change(&mut rng, clock));
                            }
                            first
                        }
                        SourceKind::Table => {
                            let rows = hold.rows.values().cloned().map(RowChange::Insert);
                            vec![SourceChange::Table(TableChange::Rows(rows.collect()))]
                        }
                        SourceKind::Value | SourceKind::Still => {
                            vec![SourceChange::Value(Held::new(hold.now(), &hold.ty))]
                        }
                    };
                    changes.extend(first.into_iter().map(|change| (*id, change)));
                    continue;
                }
                if rng.one_in(3) && sources.len() > 1 {
                    continue;
                }
                let change = hold.change(&mut rng, clock);
                changes.extend(change.into_iter().map(|change| (*id, change)));
            }
            let named: Vec<(String, SourceChange)> = changes
                .iter()
                .map(|(id, c)| {
                    (
                        sources.iter().find(|s| s.0 == *id).unwrap().1.clone(),
                        c.clone(),
                    )
                })
                .collect();
            log += &format!("  step {step}\n{}", shown_changes(&named));
            STEPS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let expected = world.single(&built);
            let given = view.step(changes).map_err(|e| e.0)?;
            if as_rows {
                passed_on.extend(given.rows.clone());
                match &given.change {
                    Some(Change::Set(Held::List(rows))) => {
                        passed_on.extend(rows.values().map(Held::to_value));
                    }
                    Some(Change::List(list)) => {
                        for (_, entry) in list.entries() {
                            let Entry::Insert { value, .. } = entry else {
                                return Err("a row that only comes changed".into());
                            };
                            passed_on.push(value.to_value());
                        }
                    }
                    None => {}
                    Some(other) => return Err(format!("not rows: {other:?}")),
                }
                match (&expected, &given.error) {
                    (Ok(expected), None) => accounted(&passed_on, expected, true)?,
                    (Err(_), Some(_)) => break,
                    _ => return Err(format!("{expected:?} but {:?}", given.error)),
                }
                if load {
                    save(&mut saved, view.changes());
                    view =
                        View::new(&built.plan, built.root, &catalog, options).map_err(|e| e.0)?;
                    view.load(stored(&saved)).map_err(|e| e.0)?;
                    view.give_rows();
                    view.note_changes();
                }
                continue;
            }
            if let Some(change) = &given.change {
                result = apply(&result, change).map_err(|e| format!("{e}\nchange {change:?}"))?;
            }
            match (&expected, &given.error) {
                (Ok(expected), None) if same(&result.to_value(), expected) => {}
                (Err(_), Some(_)) => {
                    ERRORS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
                _ => {
                    return Err(format!(
                        "  single {}\n  view   {} {:?}",
                        expected.map_or_else(|e| format!("error {e}"), |v| shown(&v)),
                        shown(&result.to_value()),
                        given.error
                    ))
                }
            }
            if load && rng.one_in(2) {
                save(&mut saved, view.changes());
                if rng.one_in(2) {
                    view =
                        View::new(&built.plan, built.root, &catalog, options).map_err(|e| e.0)?;
                    view.load(stored(&saved)).map_err(|e| e.0)?;
                    view.note_changes();
                }
            }
        }
        Ok(())
    });
    result.map(|()| bulk).map_err(|e| {
        format!("query {query}\nseed {seed} load {load} bulk {bulk} {options:?}\n{log}{e}")
    })
}

pub fn report(failures: Vec<String>) {
    let show = setting("NQL_SHOW", 1500) as usize;
    for failure in &failures {
        let first: String = failure.chars().take(show).collect();
        println!("--- {first}\n");
    }
    println!("{} fail", failures.len());
    if std::env::var("NQL_SOFT").is_err() {
        assert!(failures.is_empty());
    }
}

pub fn wanted(query: &str) -> bool {
    let only = std::env::var("NQL_QUERY").ok();
    only.is_none_or(|only| query.contains(&only))
}

/// The shortest failure among runs of a few steps, for a query that fails.
pub fn shortest(run: impl Fn(u64, usize) -> std::result::Result<(), String>) -> Option<String> {
    let mut best: Option<String> = None;
    for steps in [1, 2, 3, 4, 6, 12, 20] {
        for seed in 0..setting("NQL_SHRINK", 300) {
            if let Err(e) = run(seed, steps) {
                if best
                    .as_ref()
                    .is_none_or(|b| e.lines().count() < b.lines().count())
                {
                    best = Some(e);
                }
            }
        }
        if best.is_some() {
            break;
        }
    }
    best
}

/// Every row given is one of the single run's, each once, none missing at the
/// end.
fn accounted(given: &[Value], single: &Value, over: bool) -> std::result::Result<(), String> {
    let Value::List(rows) = single else {
        return Err(format!("not rows: {}", shown(single)));
    };
    let mut left: Vec<&Value> = rows.iter().collect();
    for row in given {
        match left.iter().position(|other| same(row, other)) {
            Some(found) => {
                left.remove(found);
            }
            None => {
                return Err(format!(
                    "  given {}\n  single {}",
                    shown(row),
                    shown(single)
                ))
            }
        }
    }
    match over && !left.is_empty() {
        true => Err(format!(
            "  never given {}",
            shown(&Value::List(left.into_iter().cloned().collect()))
        )),
        false => Ok(()),
    }
}
