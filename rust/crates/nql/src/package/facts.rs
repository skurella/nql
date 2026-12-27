//! Facts of a source that its package knows nothing of: which field is the
//! event time, how late a row may be, which rows are copies, and whether it is
//! followed. A source with facts is a wrapper around the package's own.
//!
//! **Late.** Each partition has a watermark, the greatest event time seen in it
//! less the lateness. A row before its own partition's watermark, as it was
//! before the row, is late: it is not part of the source, in one run as in a
//! followed one, since it is decided row by row from the partition alone. The
//! source's watermark is the least of its partitions'; with `idle`, a partition
//! quiet that long stops counting, and with all quiet the watermark follows the
//! clock less the lateness. Both only where the log says it has caught up: what
//! is still to be read is not quiet. The watermark is part of the position;
//! which partitions were quiet is not, so a restart hears them out again.
//!
//! **No time.** A source that names an `event_time` says every row has one. A
//! row whose field is null, missing or no time is not part of a source whose
//! rows only come. What else is wrong in a row is the query's business.
//!
//! **Copies.** `unique` holds within a partition, like lateness, so that what
//! is a copy does not depend on which partition was read first. A row whose id
//! holds a null or an error has no id, and is no copy. With `lateness`, an id
//! is remembered until its partition's watermark has passed the time of the row
//! that brought it: decided by the partition's rows alone, so however they are
//! read. When the memory of it is dropped makes no difference.

use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs::OpenOptions;
use std::hash::{Hash as _, Hasher as _};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::{
    Accept, Batch, Batches, Commit, Commits, Feed, Key, Log, Options, PackageError, Reader,
    Request, Result, Run, Source, TableChange, Wanted,
};
use crate::change::Key as Id;
use crate::exec::format_result_json;
use crate::types::element::Kind;
use crate::types::time::Timestamp;
use crate::types::ty::{strip, NqlType};
use crate::types::value::{Object, Value};

/// The time now, which a test can set.
pub type Clock = Arc<dyn Fn() -> Timestamp + Send + Sync>;

/// The facts given of one source.
#[derive(Clone)]
pub struct Facts {
    event_time: Option<String>,
    lateness: Option<Duration>,
    late: Option<PathBuf>,
    idle: Option<Duration>,
    max_ahead: Option<Duration>,
    unique: Vec<String>,
    changes: bool,
    clock: Clock,
    /// How long a partition has been quiet is told by this: a clock that does
    /// not jump.
    ticks: Clock,
}

/// How many rows were set aside, and why.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub late: u64,
    /// Further ahead of the clock than `max_ahead`.
    pub ahead: u64,
    /// With no event time: the field is null, missing or no time.
    pub untimed: u64,
    /// Copies by `unique`.
    pub copies: u64,
}

impl Counts {
    fn and(self, more: Counts) -> Counts {
        Counts {
            late: self.late + more.late,
            ahead: self.ahead + more.ahead,
            untimed: self.untimed + more.untimed,
            copies: self.copies + more.copies,
        }
    }
}

/// What a source with facts has set aside, in all its reads.
#[derive(Default)]
pub struct Aside {
    late: AtomicU64,
    ahead: AtomicU64,
    untimed: AtomicU64,
    copies: AtomicU64,
    /// Whether the ids of all rows are kept: `unique` with nothing to forget
    /// them by.
    keeps_all: bool,
}

impl Aside {
    pub fn counts(&self) -> Counts {
        Counts {
            late: self.late.load(Ordering::Relaxed),
            ahead: self.ahead.load(Ordering::Relaxed),
            untimed: self.untimed.load(Ordering::Relaxed),
            copies: self.copies.load(Ordering::Relaxed),
        }
    }

    /// Whether the memory `unique` takes grows with every row.
    pub fn keeps_all_ids(&self) -> bool {
        self.keeps_all
    }
}

fn now() -> Timestamp {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    let since = since.unwrap_or_default();
    Timestamp {
        secs: i64::try_from(since.as_secs()).unwrap_or(i64::MAX),
        nanos: since.subsec_nanos(),
    }
}

/// The time since the first call, which no change of the clock moves.
fn ticks() -> Timestamp {
    static START: OnceLock<Instant> = OnceLock::new();
    let since = START.get_or_init(Instant::now).elapsed();
    Timestamp {
        secs: i64::try_from(since.as_secs()).unwrap_or(i64::MAX),
        nanos: since.subsec_nanos(),
    }
}

/// `time` moved `by` back, or forward.
fn shifted(time: Timestamp, by: Duration, back: bool) -> Timestamp {
    let sign = if back { -1 } else { 1 };
    let secs = sign * i64::try_from(by.as_secs()).unwrap_or(i64::MAX);
    let nanos = i64::from(time.nanos) + i64::from(sign as i32) * i64::from(by.subsec_nanos());
    Timestamp {
        secs: time
            .secs
            .saturating_add(secs)
            .saturating_add(nanos.div_euclid(1_000_000_000)),
        nanos: nanos.rem_euclid(1_000_000_000) as u32,
    }
}

impl Facts {
    /// The options that are facts, of any package.
    pub const NAMES: [&'static str; 7] = [
        "event_time",
        "lateness",
        "late",
        "idle",
        "max_ahead",
        "unique",
        "changes",
    ];

    /// Takes the facts out of `options`, leaving the package's own.
    pub fn take(options: &mut Options) -> Result<Facts> {
        let mut duration = |name: &str, zero: bool| -> Result<Option<Duration>> {
            let Some(value) = options.remove(name) else {
                return Ok(None);
            };
            let written = value.as_str().and_then(length);
            match written.filter(|d| zero || !d.is_zero()) {
                Some(length) => Ok(Some(length)),
                None => Err(PackageError::new(format!(
                    "{name}: {value} is no length of time, as 30s or \"5 minutes\""
                ))),
            }
        };
        let lateness = duration("lateness", true)?;
        let idle = duration("idle", false)?;
        let max_ahead = duration("max_ahead", true)?;
        let mut text = |name: &str| -> Result<Option<String>> {
            match options.remove(name) {
                None => Ok(None),
                Some(serde_json::Value::String(text)) => Ok(Some(text)),
                Some(other) => Err(PackageError::new(format!("{name}: {other} is no text"))),
            }
        };
        let event_time = text("event_time")?;
        let late = text("late")?.map(|path| super::path_of(&path));
        let unique = match options.remove("unique") {
            None => Vec::new(),
            Some(serde_json::Value::String(field)) => vec![field],
            Some(value) => serde_json::from_value(value.clone()).map_err(|_| {
                PackageError::new(format!("unique: {value} is no field or list of fields"))
            })?,
        };
        let changes = match options.remove("changes") {
            None => true,
            Some(serde_json::Value::Bool(changes)) => changes,
            Some(other) => return Err(PackageError::new(format!("changes: {other} is no bool"))),
        };
        Ok(Facts {
            event_time,
            lateness,
            late,
            idle,
            max_ahead,
            unique,
            changes,
            clock: Arc::new(now),
            ticks: Arc::new(ticks),
        })
    }

    /// These facts by another clock.
    pub fn with_clock(mut self, clock: Clock) -> Facts {
        (self.clock, self.ticks) = (clock.clone(), clock);
        self
    }

    /// Whether any fact decides which rows are the source's.
    fn decides(&self) -> bool {
        let limits = self.lateness.is_some() || self.max_ahead.is_some();
        limits || !self.unique.is_empty()
    }

    /// `source` with these facts, checked against its type and reader.
    pub fn apply(self, source: Source) -> Result<Source> {
        // What a fact needs beside it.
        let needs = [
            (
                self.lateness.is_some(),
                "lateness",
                "event_time",
                self.event_time.is_some(),
            ),
            (
                self.max_ahead.is_some(),
                "max_ahead",
                "event_time",
                self.event_time.is_some(),
            ),
            (
                self.idle.is_some(),
                "idle",
                "lateness",
                self.lateness.is_some(),
            ),
            (
                self.late.is_some(),
                "late",
                "event_time",
                self.event_time.is_some(),
            ),
        ];
        for (given, fact, other, there) in needs {
            if given && !there {
                return Err(PackageError::new(format!("{fact} needs {other}")));
            }
        }

        if self.event_time.is_none() && !self.decides() {
            return match self.changes {
                true => Ok(source),
                false => Ok(Source::new(source.ty, ReadOnce(source.reader))),
            };
        }
        let row = match &source.ty.kind {
            Kind::List(_) => strip(&source.ty, 1).clone(),
            _ => {
                return Err(PackageError::new(
                    "facts of rows need a source that is a list",
                ))
            }
        };
        if row.kind.as_struct().is_none() {
            return Err(PackageError::new(
                "event_time and unique name fields: the source's rows have none; \
                 give it a type",
            ));
        }
        let field = |fact: &str, name: &str| -> Result<(usize, NqlType)> {
            let found = row.kind.as_struct().and_then(|record| {
                let index = record.field_index(name)?;
                Some((index, record.fields[index].ty.clone()))
            });
            found.ok_or_else(|| {
                PackageError::new(format!("{fact}: the rows have no field '{name}'"))
            })
        };
        let event_time = match &self.event_time {
            None => None,
            Some(name) => {
                let (index, ty) = field("event_time", name)?;
                let time = ty.kind.as_primitive().is_some_and(|p| {
                    matches!(
                        p.domain(),
                        crate::types::domain::Domain::Date
                            | crate::types::domain::Domain::Timestamp { .. }
                    )
                });
                if !time || ty.optional {
                    return Err(PackageError::new(format!(
                        "event_time: '{name}' must be a date or a timestamp that is never null"
                    )));
                }
                Some(index)
            }
        };
        let unique = self
            .unique
            .iter()
            .map(|name| Ok(field("unique", name)?.0))
            .collect::<Result<Vec<usize>>>()?;
        if (self.decides() || self.late.is_some()) && !source.reader.arrives() {
            return Err(PackageError::new(
                "lateness, max_ahead, late and unique need rows that only come, in an order: \
                 this source's rows can change",
            ));
        }
        // Without an event time a row is set aside, which takes rows that only
        // come: where they can change, the field is read and nothing is taken.
        let filters = self.decides() || (event_time.is_some() && source.reader.arrives());
        let keeps_all = !unique.is_empty() && (event_time.is_none() || self.lateness.is_none());
        let rules = Rules {
            event_time,
            unique,
            row,
            filters,
            facts: self,
            aside: Arc::new(Aside {
                keeps_all,
                ..Aside::default()
            }),
            written: Mutex::default(),
        };
        Ok(Source::new(
            source.ty,
            Timed {
                inner: source.reader,
                rules: Arc::new(rules),
            },
        ))
    }
}

/// `500ms`, `30s`, `1m`, `2h`, `1d`, or `5 minutes`.
pub fn length(text: &str) -> Option<Duration> {
    let digits = text.len() - text.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let (count, unit) = text.split_at(digits);
    let count: u64 = count.parse().ok()?;
    let millis: u64 = match unit.trim() {
        "ms" => 1,
        "s" | "second" | "seconds" => 1_000,
        "m" | "minute" | "minutes" => 60_000,
        "h" | "hour" | "hours" => 3_600_000,
        "d" | "day" | "days" => 86_400_000,
        "week" | "weeks" => 604_800_000,
        _ => return None,
    };
    Some(Duration::from_millis(count.checked_mul(millis)?))
}

/// A source that is read and not followed.
struct ReadOnce(Arc<dyn Reader>);

impl Reader for ReadOnce {
    fn read(&self, keys: &[Key], request: &Request, run: &Run) -> Result<Batches> {
        self.0.read(keys, request, run)
    }

    fn accept(&self, request: &Request) -> Accept {
        self.0.accept(request)
    }

    fn describe(&self, request: &Request) -> String {
        format!("{}, read once", self.0.describe(request))
    }
}

struct Rules {
    event_time: Option<usize>,
    unique: Vec<usize>,
    row: NqlType,
    /// Whether some rows may not be the source's.
    filters: bool,
    facts: Facts,
    aside: Arc<Aside>,
    /// The lines `late` holds, by their hashes, once it has been read.
    written: Mutex<Option<HashSet<u64>>>,
}

/// What has been seen of a source's rows, in one read or one following.
#[derive(Clone, Default)]
struct Gate {
    /// Each partition's greatest event time.
    parts: BTreeMap<i64, Option<Timestamp>>,
    /// The partitions that do not count, having been quiet.
    idle: BTreeSet<i64>,
    /// The greatest watermark the source has had.
    reached: Option<Timestamp>,
    /// What this pass over the source has set aside.
    aside: Counts,
    /// What was set aside up to the position this pass goes on from.
    before: Counts,
    /// The ids seen, each with the event time of the row that brought it; and
    /// those a watermark will pass, by partition and time.
    seen: BTreeMap<Id, Option<Timestamp>>,
    by_time: BTreeSet<(i64, Timestamp, Id)>,
    /// Where the ids are kept entry by entry and not in the position: those
    /// that came (with their time) or went since they were last asked for.
    noted: Option<BTreeMap<Id, Option<Option<Timestamp>>>>,
}

enum Why {
    Late,
    Ahead,
    Untimed,
    Copy,
}

impl Gate {
    /// Takes in an id that was seen, as `id_value` wrote it, and its time.
    fn seen_at(&mut self, id: &Value, time: &Value) -> Result<()> {
        let wrong = || PackageError::new("not an id of a source with facts");
        let id = id_of(id).ok_or_else(wrong)?;
        let Some(&Value::Int(part)) = id.decode().first() else {
            return Err(wrong());
        };
        let time = match time {
            Value::Text(text) => Some(Timestamp::parse(text).ok_or_else(wrong)?.0),
            _ => None,
        };
        self.by_time
            .extend(time.map(|time| (part, time, id.clone())));
        self.seen.insert(id, time);
        Ok(())
    }

    /// The watermark of one partition.
    fn of_part(&self, part: i64, lateness: Duration) -> Option<Timestamp> {
        let greatest = self.parts.get(&part).copied().flatten()?;
        Some(shifted(greatest, lateness, true))
    }

    /// Decides one row of `part`, and notes it.
    fn admit(&mut self, rules: &Rules, part: i64, row: &Value, now: Timestamp) -> Option<Why> {
        let facts = &rules.facts;
        let Value::Struct(fields) = row else {
            return None;
        };
        let time = match rules.event_time.map(|at| &fields[at]) {
            None => None,
            Some(Value::Timestamp(time)) => Some(*time),
            Some(Value::Date(days)) => Some(Timestamp::from_date(*days)),
            // Null, or an error value for what is missing or no time.
            Some(_) => return Some(Why::Untimed),
        };
        if let (Some(time), Some(ahead)) = (time, facts.max_ahead) {
            if time > shifted(now, ahead, false) {
                return Some(Why::Ahead);
            }
        }
        // The partition's watermark, as the rows before this one set it.
        let own = facts.lateness.and_then(|l| self.of_part(part, l));
        if let (Some(time), Some(_)) = (time, facts.lateness) {
            // Where a partition can stop counting, what the source has passed
            // without it binds it when it comes back.
            let passed = facts.idle.and(self.reached);
            if own.max(passed).is_some_and(|limit| time < limit) {
                return Some(Why::Late);
            }
        }
        let greatest = self.parts.entry(part).or_default();
        *greatest = (*greatest).max(time);
        self.idle.remove(&part);
        if let Some(id) = rules.id(part, fields) {
            if let Some(&first) = self.seen.get(&id) {
                // Passed by the watermark, it is forgotten, dropped yet or not.
                match first.zip(own) {
                    Some((first, own)) if first < own => {
                        self.by_time.remove(&(part, first, id.clone()));
                    }
                    _ => return Some(Why::Copy),
                }
            }
            if let Some(time) = time.filter(|_| facts.lateness.is_some()) {
                self.by_time.insert((part, time, id.clone()));
            }
            if let Some(noted) = &mut self.noted {
                noted.insert(id.clone(), Some(time));
            }
            self.seen.insert(id, time);
        }
        None
    }

    /// The least of the partitions' watermarks, of those that count; None
    /// where one of them has no row yet. A quiet partition counts too while
    /// there is more to read, which may be its rows.
    fn least(&self, lateness: Duration, caught_up: bool) -> Option<Timestamp> {
        let counts = |part: &&i64| !caught_up || !self.idle.contains(part);
        let mut active = self.parts.keys().filter(counts);
        let first = self.of_part(*active.next()?, lateness)?;
        active.try_fold(first, |least, &part| {
            Some(least.min(self.of_part(part, lateness)?))
        })
    }

    /// Drops the ids whose partition's watermark has passed the time of the row
    /// that brought them: they are forgotten as of then (`admit`).
    fn forget(&mut self, lateness: Duration) {
        for &part in self.parts.keys() {
            let Some(passed) = self.of_part(part, lateness) else {
                continue;
            };
            let first = (
                part,
                Timestamp {
                    secs: i64::MIN,
                    nanos: 0,
                },
                Id::empty(),
            );
            while let Some(entry) = self.by_time.range(&first..).next() {
                if entry.0 != part || entry.1 >= passed {
                    break;
                }
                let entry = entry.clone();
                self.by_time.remove(&entry);
                if let Some(noted) = &mut self.noted {
                    noted.insert(entry.2.clone(), None);
                }
                self.seen.remove(&entry.2);
            }
        }
    }

    /// Moves the source's watermark on.
    fn advance(&mut self, rules: &Rules, now: Timestamp, caught_up: bool) {
        let Some(lateness) = rules.facts.lateness else {
            return;
        };
        let least = self.least(lateness, caught_up);
        self.reached = self.reached.max(least);
        // With every partition quiet, the clock moves it, by whole seconds.
        let quiet = self.parts.keys().all(|p| self.idle.contains(p));
        if caught_up && quiet && !self.parts.is_empty() {
            let by_clock = shifted(now, lateness, true);
            let by_clock = Timestamp {
                nanos: 0,
                ..by_clock
            };
            self.reached = self.reached.max(Some(by_clock));
        }
        self.forget(lateness);
    }
}

impl Rules {
    /// What names a row of `part` among its copies; None where the source has
    /// no `unique`, or the row no id.
    fn id(&self, part: i64, fields: &[Value]) -> Option<Id> {
        if self.unique.is_empty() {
            return None;
        }
        let part = Value::Int(part);
        let mut values = vec![&part];
        for &at in &self.unique {
            match &fields[at] {
                Value::Null | Value::Error(_) => return None,
                value => values.push(value),
            }
        }
        Some(Id::of(&values))
    }

    /// The rows of `part` that are the source's; the others are counted, and
    /// all but the copies written where `late` says.
    fn filter(
        &self,
        gate: &mut Gate,
        part: i64,
        rows: Vec<Value>,
        keep: &mut dyn FnMut(usize),
    ) -> Result<()> {
        let now = (self.facts.clock)();
        let mut set_aside = Vec::new();
        for (index, row) in rows.into_iter().enumerate() {
            // Every read and every log of the source passes the same rows, so
            // the source has set aside the most that one pass has.
            let (mine, all) = match gate.admit(self, part, &row, now) {
                None => {
                    keep(index);
                    continue;
                }
                Some(Why::Late) => (&mut gate.aside.late, &self.aside.late),
                Some(Why::Ahead) => (&mut gate.aside.ahead, &self.aside.ahead),
                Some(Why::Untimed) => (&mut gate.aside.untimed, &self.aside.untimed),
                Some(Why::Copy) => {
                    gate.aside.copies += 1;
                    let copies = gate.aside.copies;
                    self.aside.copies.fetch_max(copies, Ordering::Relaxed);
                    continue;
                }
            };
            *mine += 1;
            if all.fetch_max(*mine, Ordering::Relaxed) < *mine {
                set_aside.push(row);
            }
        }
        self.write_late(&set_aside)
    }

    fn write_late(&self, rows: &[Value]) -> Result<()> {
        let Some(path) = self.facts.late.as_ref().filter(|_| !rows.is_empty()) else {
            return Ok(());
        };
        let fail = |e: std::io::Error| PackageError::new(format!("late: {}: {e}", path.display()));
        // A row is read again by a later run, and after a restart: a line the
        // file holds is not added to it.
        let mut written = self.written.lock().expect("the late rows written");
        let written = match &mut *written {
            Some(written) => written,
            unread => unread.insert(lines_of(path).map_err(fail)?),
        };
        let mut lines = String::new();
        for row in rows {
            // One line: the writer's newlines are only between parts.
            let pretty = format_result_json(&with_errors_said(row), &self.row);
            let mut line = String::new();
            for part in pretty.lines().map(str::trim_start) {
                line.push_str(part);
                if part.ends_with(',') {
                    line.push(' ');
                }
            }
            if written.insert(hash(line.as_bytes())) {
                lines.push_str(&line);
                lines.push('\n');
            }
        }
        let file = OpenOptions::new().create(true).append(true).open(path);
        file.map_err(fail)?
            .write_all(lines.as_bytes())
            .map_err(fail)
    }

    /// The rows of `rows` that are the source's.
    fn kept<T>(
        &self,
        gate: &mut Gate,
        part: i64,
        rows: Vec<T>,
        value: fn(&T) -> Value,
    ) -> Result<Vec<T>> {
        let values = rows.iter().map(value).collect();
        let mut kept = Vec::new();
        self.filter(gate, part, values, &mut |index| kept.push(index))?;
        let mut kept = kept.into_iter().peekable();
        let rows = rows.into_iter().enumerate();
        Ok(rows
            .filter_map(|(index, row)| kept.next_if_eq(&index).map(|_| row))
            .collect())
    }
}

/// `value` with each error value in it, as a field that is no time, written as
/// `{"error": …}`: a row set aside is kept whatever is wrong in it.
fn with_errors_said(value: &Value) -> Value {
    let all = |values: &[Value]| values.iter().map(with_errors_said).collect();
    match value {
        Value::Error(message) => {
            let said = [("error", Value::Text(message.clone()))];
            Value::Object(Arc::new(Object::from_pairs(said)))
        }
        Value::Struct(fields) => Value::Struct(all(fields)),
        Value::List(items) => Value::List(all(items)),
        other => other.clone(),
    }
}

fn hash(line: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    line.hash(&mut hasher);
    hasher.finish()
}

/// The hashes of the lines of the file at `path`; none where there is no file.
fn lines_of(path: &Path) -> std::io::Result<HashSet<u64>> {
    let text = match std::fs::read(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e),
    };
    let lines = text.split(|b| *b == b'\n').filter(|line| !line.is_empty());
    Ok(lines.map(hash).collect())
}

/// The package's reader, giving only the rows that are the source's.
struct Timed {
    inner: Arc<dyn Reader>,
    rules: Arc<Rules>,
}

impl Reader for Timed {
    fn event_time(&self) -> Option<(&str, bool)> {
        let at = self.rules.event_time?;
        let row = self.rules.row.kind.as_struct()?;
        Some((&row.fields[at].name, self.rules.facts.lateness.is_some()))
    }

    fn read(&self, keys: &[Key], request: &Request, run: &Run) -> Result<Batches> {
        let batches = self.inner.read(keys, request, run)?;
        if !self.rules.filters {
            return Ok(batches);
        }
        let rules = self.rules.clone();
        let mut gate = Gate::default();
        Ok(Batches::new(batches.map(move |batch| {
            let batch = batch?;
            let part = batch.part();
            let rows = rules.kept(&mut gate, part, batch.into_rows(), Value::clone)?;
            if let Some(lateness) = rules.facts.lateness {
                gate.forget(lateness);
            }
            Ok(Batch::of_partition(part, rows))
        })))
    }

    fn accept(&self, request: &Request) -> Accept {
        // A filter or a limit done by the reader would change what is seen.
        match self.rules.filters {
            true => Accept::No,
            false => self.inner.accept(request),
        }
    }

    fn describe(&self, request: &Request) -> String {
        self.inner.describe(request)
    }

    fn feed(&self) -> Option<Feed> {
        let feed = self.inner.feed().filter(|_| self.rules.facts.changes)?;
        if !self.rules.filters {
            return Some(feed);
        }
        Some(Feed {
            log: Arc::new(TimedLog {
                inner: feed.log,
                rules: self.rules.clone(),
            }),
            ..feed
        })
    }

    fn aside(&self) -> Option<Arc<Aside>> {
        self.rules.filters.then(|| self.rules.aside.clone())
    }
}

/// The package's log of one table, with the rows that are not the source's
/// taken out, and the source's watermark.
struct TimedLog {
    inner: Arc<dyn Log>,
    rules: Arc<Rules>,
}

impl TimedLog {
    /// `kept`: with a state, the ids it holds.
    fn timed(
        &self,
        tables: &[Wanted],
        from: Option<&Value>,
        kept: Option<Vec<(Value, Value)>>,
        run: &Run,
    ) -> Result<Box<dyn Commits>> {
        if tables.len() != 1 {
            return Err(PackageError::new("a log with facts is of one table"));
        }
        let (mut gate, inner) = match from {
            None => (Gate::default(), None),
            Some(position) => {
                let (gate, inner) = restored(position)?;
                (gate, Some(inner))
            }
        };
        let inner = match &kept {
            Some(_) => self
                .inner
                .open_keeping(tables, inner.as_ref(), Vec::new(), run)?,
            None => self.inner.open(tables, inner.as_ref(), run)?,
        };
        if let Some(kept) = kept {
            gate.noted = Some(BTreeMap::new());
            for (id, time) in kept {
                gate.seen_at(&id, &time)?;
            }
        }
        Ok(Box::new(TimedCommits {
            inner,
            rules: self.rules.clone(),
            gate,
            heard: BTreeMap::new(),
        }))
    }
}

impl Log for TimedLog {
    fn open(&self, tables: &[Wanted], from: Option<&Value>, run: &Run) -> Result<Box<dyn Commits>> {
        self.timed(tables, from, None, run)
    }

    fn open_keeping(
        &self,
        tables: &[Wanted],
        from: Option<&Value>,
        kept: Vec<(Value, Value)>,
        run: &Run,
    ) -> Result<Box<dyn Commits>> {
        self.timed(tables, from, Some(kept), run)
    }

    fn describe(&self) -> String {
        self.inner.describe()
    }

    fn for_reader(&self, reader: &str, keeps: bool) -> Option<Arc<dyn Log>> {
        let inner = self.inner.for_reader(reader, keeps)?;
        Some(Arc::new(TimedLog {
            inner,
            rules: self.rules.clone(),
        }))
    }

    fn behind(&self, tables: &[Wanted], from: &Value) -> Result<Option<String>> {
        let (_, inner) = restored(from)?;
        self.inner.behind(tables, &inner)
    }

    fn shown(&self, from: &Value) -> Value {
        match restored(from) {
            Ok((_, inner)) => self.inner.shown(&inner),
            Err(_) => from.clone(),
        }
    }

    fn holds(&self) -> Option<String> {
        self.inner.holds()
    }

    fn left(&self) -> Result<Vec<(String, String)>> {
        self.inner.left()
    }
}

struct TimedCommits {
    inner: Box<dyn Commits>,
    rules: Arc<Rules>,
    gate: Gate,
    /// The ticks at which each partition last gave a row, or was first seen.
    heard: BTreeMap<i64, Timestamp>,
}

impl Commits for TimedCommits {
    fn next(&mut self, wait: Duration) -> Result<Commit> {
        let mut commit = self.inner.next(wait)?;
        let now = (self.rules.facts.clock)();
        let tick = (self.rules.facts.ticks)();
        let mut changes = Vec::new();
        for (table, change) in commit.changes {
            let TableChange::Append { part, rows } = change else {
                return Err(PackageError::new(
                    "rows of a source with facts changed, which they do not allow",
                ));
            };
            // An append of no rows says a partition is there.
            self.gate.parts.entry(part).or_default();
            if !rows.is_empty() {
                self.heard.insert(part, tick);
            }
            let rows = self
                .rules
                .kept(&mut self.gate, part, rows, |(_, row)| row.clone())?;
            if !rows.is_empty() {
                changes.push((table, TableChange::Append { part, rows }));
            }
        }
        commit.changes = changes;

        // A quiet partition stops counting, once all there was is read.
        if let (Some(idle), true) = (self.rules.facts.idle, commit.caught_up) {
            for &part in self.gate.parts.keys() {
                let heard = *self.heard.entry(part).or_insert(tick);
                if tick >= shifted(heard, idle, false) {
                    self.gate.idle.insert(part);
                }
            }
        }
        self.gate.advance(&self.rules, now, commit.caught_up);
        commit.position = commit.position.map(|at| stored(&self.gate, at));
        Ok(commit)
    }

    fn watermark(&self) -> Option<Timestamp> {
        self.gate.reached
    }

    fn remembered(&mut self) -> Vec<(Value, Option<Value>)> {
        let Some(noted) = &mut self.gate.noted else {
            return Vec::new();
        };
        let noted = std::mem::take(noted).into_iter();
        noted
            .map(|(id, time)| (id_value(&id), time.map(time_value)))
            .collect()
    }

    fn stored(&mut self, position: &Value) -> Result<()> {
        let (_, inner) = restored(position)?;
        self.inner.stored(&inner)
    }
}

// --- The position -------------------------------------------------------------

fn time_value(time: Option<Timestamp>) -> Value {
    match time {
        Some(time) => Value::Text(time.format(true).into()),
        None => Value::Bool(false),
    }
}

/// An id as a plain value that gives it back exactly: its bytes in hex, since a
/// position is kept as JSON, which holds no date.
fn id_value(id: &Id) -> Value {
    let hex: String = id.as_bytes().iter().map(|b| format!("{b:02x}")).collect();
    Value::Text(hex.into())
}

fn id_of(value: &Value) -> Option<Id> {
    let Value::Text(hex) = value else {
        return None;
    };
    let bytes = (0..hex.len()).step_by(2).map(|at| {
        let byte = hex.get(at..at + 2)?;
        u8::from_str_radix(byte, 16).ok()
    });
    Id::from_bytes(&bytes.collect::<Option<Vec<u8>>>()?)
}

/// The position to go on from: the log's, and what was decided.
fn stored(gate: &Gate, at: Value) -> Value {
    let pair = |a: Value, b: Value| Value::List(vec![a, b]);
    let parts = gate.parts.iter();
    let parts = parts.map(|(&part, &time)| pair(Value::Int(part), time_value(time)));
    // Kept entry by entry, the ids are not in the position.
    let held = gate.noted.is_none().then(|| gate.seen.iter());
    let seen = held.into_iter().flatten();
    let seen = seen.map(|(id, &time)| pair(id_value(id), time_value(time)));
    let pairs = [
        ("at", at),
        ("parts", Value::List(parts.collect())),
        ("reached", time_value(gate.reached)),
        ("seen", Value::List(seen.collect())),
        ("aside", counts_value(gate.before.and(gate.aside))),
    ];
    Value::Object(Arc::new(Object::from_pairs(pairs)))
}

fn counts_value(counts: Counts) -> Value {
    let pairs = [
        ("late", counts.late),
        ("ahead", counts.ahead),
        ("untimed", counts.untimed),
        ("copies", counts.copies),
    ];
    let pairs = pairs.map(|(why, rows)| (why, Value::Int(rows as i64)));
    Value::Object(Arc::new(Object::from_pairs(pairs)))
}

/// The rows set aside up to `position`, of all the passes that led to it; None
/// for a position of a source without facts.
pub(crate) fn set_aside_up_to(position: &Value) -> Option<Counts> {
    let Value::Object(position) = position else {
        return None;
    };
    let Some(Value::Object(counts)) = position.get("aside") else {
        return None;
    };
    let rows = |why| match counts.get(why) {
        Some(&Value::Int(rows)) => rows as u64,
        _ => 0,
    };
    Some(Counts {
        late: rows("late"),
        ahead: rows("ahead"),
        untimed: rows("untimed"),
        copies: rows("copies"),
    })
}

fn restored(position: &Value) -> Result<(Gate, Value)> {
    let wrong = || PackageError::new("not a position of a source with facts");
    let Value::Object(object) = position else {
        return Err(wrong());
    };
    let list = |name: &str| match object.get(name) {
        Some(Value::List(items)) => Ok(items),
        _ => Err(wrong()),
    };
    let time = |value: &Value| -> Result<Option<Timestamp>> {
        match value {
            Value::Text(text) => Ok(Some(Timestamp::parse(text).ok_or_else(wrong)?.0)),
            _ => Ok(None),
        }
    };
    let pair = |value: &Value| match value {
        Value::List(pair) if pair.len() == 2 => Ok((pair[0].clone(), pair[1].clone())),
        _ => Err(wrong()),
    };
    let mut gate = Gate {
        reached: time(object.get("reached").ok_or_else(wrong)?)?,
        before: set_aside_up_to(position).ok_or_else(wrong)?,
        ..Gate::default()
    };
    for entry in list("parts")? {
        let (Value::Int(part), greatest) = pair(entry)? else {
            return Err(wrong());
        };
        gate.parts.insert(part, time(&greatest)?);
    }
    for entry in list("seen")? {
        let (id, at) = pair(entry)?;
        gate.seen_at(&id, &at)?;
    }
    Ok((gate, object.get("at").ok_or_else(wrong)?.clone()))
}
