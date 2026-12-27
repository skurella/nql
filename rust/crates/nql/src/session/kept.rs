//! A followed query kept in a place, and, with a state, one that goes on where
//! it was after a restart, without losing or repeating anything.
//!
//! With a state, each commit is made in this order:
//!
//! 1. the state: what the view holds that differs, and with it the change of the
//!    result, the positions of the sources and the position the place is to be
//!    at after it, all or none;
//! 2. the place: the change, and that position;
//! 3. the sources' logs are told they may forget.
//!
//! So the place is at the state's position or at the one before it. Started
//! again, a place at the one before is given the kept change; one at any other
//! is refused. A place that holds no positions is written anew from the whole
//! value, which only then is kept.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::follow::{Following, Moved, Resume};
use super::identity::{difference, identity, Identity};
use super::{session_error, start_over, Error, Prepared};
use crate::change::bytes::{decode, encode, Reader, Writer};
use crate::change::{Change, Entry, Held, Key};
use crate::maintain::{self, SavedResult, FORMAT, RESULT};
use crate::package::{Positions, Replica, Run, Shape, StateStore, Written};
use crate::types::element::Kind;
use crate::types::time::Timestamp;
use crate::types::value::{Object, Value};

/// What the node of an entry that a log gave to be kept starts with; the log's
/// name follows.
pub(super) const MEMORY: &str = "memory.";
/// The node of the state's entry that is about the whole view.
pub(super) const VIEW: &str = "view";
/// The key of a place's position that no source has: it tells one commit from
/// every other.
const COMMIT: &str = "#";

/// Where a followed query is kept, and how.
pub struct Keeping {
    pub place: Box<dyn Replica>,
    /// Without one, a run starts over.
    pub state: Option<Box<dyn StateStore>>,
    /// With a state: the least time between two commits.
    pub every: Duration,
    /// One step, one commit of the state and one change of the place for each
    /// commit of a source, none merged with the next; `every` is then not used.
    pub each_commit: bool,
    /// Forget what the state holds, and write the place anew.
    pub rebuild: bool,
    /// The name the view reads its sources as, where a server keeps something
    /// for each reader.
    pub reader: Option<String>,
    /// What the sources are beyond their types, as the caller knows them; empty:
    /// as their readers say.
    pub options: Vec<(String, String)>,
    /// Each row once, when it is final, as `Prepared::follow_final` gives
    /// them.
    pub final_rows: bool,
}

impl Keeping {
    pub fn new(place: Box<dyn Replica>) -> Keeping {
        Keeping {
            place,
            state: None,
            every: Duration::ZERO,
            each_commit: false,
            rebuild: false,
            reader: None,
            options: Vec::new(),
            final_rows: false,
        }
    }
}

/// What the place was last given.
#[derive(Clone, Default)]
struct Given {
    before: Option<Positions>,
    now: Option<Positions>,
    /// The change from `before` to `now`, for a place that holds positions.
    change: Option<Change>,
}

/// The state's entry about the whole view.
#[derive(Clone, Default)]
pub(super) struct Meta {
    pub(super) identity: Identity,
    /// Where every log is, as the view holds it.
    pub(super) positions: Option<Positions>,
    given: Given,
    /// Names the state, and counts what the place was given.
    name: String,
    count: u64,
    /// The rows of a result that is a list.
    pub(super) rows: Option<usize>,
    /// When the state was last written.
    pub(super) written: Option<Timestamp>,
}

fn some(w: &mut Writer, value: Option<&Value>) {
    match value {
        Some(value) => {
            w.number(1);
            w.value(value);
        }
        None => w.number(0),
    }
}

fn option(r: &mut Reader) -> Option<Option<Value>> {
    match r.number()? {
        0 => Some(None),
        _ => r.value().map(Some),
    }
}

fn text(r: &mut Reader) -> Option<String> {
    String::from_utf8(r.bytes()?.to_vec()).ok()
}

impl Meta {
    fn write(&self) -> Vec<u8> {
        encode(|w| {
            w.number(FORMAT);
            w.number(self.identity.len() as u64);
            for (name, value) in &self.identity {
                w.bytes(name.as_bytes());
                w.bytes(value.as_bytes());
            }
            some(w, self.positions.as_ref());
            some(w, self.given.before.as_ref());
            some(w, self.given.now.as_ref());
            match &self.given.change {
                Some(change) => {
                    w.number(1);
                    w.change(change);
                }
                None => w.number(0),
            }
            w.bytes(self.name.as_bytes());
            w.number(self.count);
            w.number(self.rows.map_or(0, |rows| rows as u64 + 1));
            some(w, self.written.map(Value::Timestamp).as_ref());
        })
    }

    pub(super) fn read(bytes: &[u8]) -> Option<Meta> {
        decode(bytes, |r| {
            if r.number()? != FORMAT {
                return None;
            }
            let count = r.number()?;
            let identity = (0..count).map(|_| Some((text(r)?, text(r)?)));
            let identity = identity.collect::<Option<_>>()?;
            let positions = option(r)?;
            let before = option(r)?;
            let now = option(r)?;
            let change = match r.number()? {
                0 => None,
                _ => Some(r.change()?),
            };
            Some(Meta {
                identity,
                positions,
                given: Given {
                    before,
                    now,
                    change,
                },
                name: text(r)?,
                count: r.number()?,
                rows: usize::try_from(r.number()?).ok()?.checked_sub(1),
                written: match option(r)? {
                    Some(Value::Timestamp(written)) => Some(written),
                    _ => None,
                },
            })
        })
    }
}

/// Whether two positions say the same.
fn same(a: Option<&Positions>, b: Option<&Positions>) -> bool {
    a.map(Key::of_value) == b.map(Key::of_value)
}

/// `positions` without what tells the commits apart.
fn of_logs(positions: &Positions) -> Positions {
    match positions {
        Value::Object(object) => {
            let logs = object.iter().filter(|(name, _)| *name != COMMIT);
            let logs = logs.map(|(name, at)| (name, at.clone()));
            Value::Object(Arc::new(Object::from_pairs(logs)))
        }
        other => other.clone(),
    }
}

/// How many rows a list of `rows` has after `change`; None for no list.
fn count(rows: Option<usize>, change: &Change) -> Option<usize> {
    match change {
        Change::Set(Held::List(all)) => Some(all.len()),
        Change::List(list) => {
            let entries = list.entries().iter();
            entries.fold(rows, |count, (_, entry)| match entry {
                Entry::Insert { .. } => count.map(|count| count + 1),
                Entry::Remove => count.map(|count| count - 1),
                Entry::Update { .. } => count,
            })
        }
        _ => None,
    }
}

fn now() -> Timestamp {
    let since = std::time::UNIX_EPOCH.elapsed().unwrap_or_default();
    Timestamp {
        secs: i64::try_from(since.as_secs()).unwrap_or(i64::MAX),
        nanos: since.subsec_nanos(),
    }
}

/// A name no other state has.
fn new_name() -> String {
    let since = std::time::UNIX_EPOCH.elapsed().unwrap_or_default();
    format!("{:x}.{:x}", since.as_nanos(), std::process::id())
}

/// A state and what was last written to it.
struct Saved {
    store: Box<dyn StateStore>,
    meta: Meta,
    /// The bytes of the meta entry that is stored.
    written: Vec<u8>,
    every: Duration,
    committed: Instant,
    /// A step was made since the last commit.
    behind: bool,
    /// Where the place was when this began, which is where it is before the
    /// first change this state gives it.
    found_at: Option<Positions>,
    /// The result, saved beside the view for a place that is written anew from
    /// it after a restart.
    result: Option<SavedResult>,
}

/// A followed query kept in a place.
pub struct Kept {
    following: Following,
    place: Box<dyn Replica>,
    saved: Option<Saved>,
    /// With a state: the changes since the last commit, as one.
    buffered: Option<Change>,
    /// Where the logs were at the last step whose result was no error, which
    /// is where the value that the place is given is.
    good: Option<Positions>,
    /// The rows of a result that is a list, counted from its changes.
    rows: Option<usize>,
    /// The place holds positions, so that a restart needs no whole value.
    positioned: bool,
    /// The place holds a value that changes apply to.
    ready: bool,
    /// The latest time a source gave what has not been written yet.
    time: Option<Timestamp>,
    /// A commit failed part of the way: nothing more is written.
    broken: bool,
    /// The state and the place have been written since this began.
    committed: bool,
}

impl Prepared {
    /// Follows the query into a place. With a state that holds something, goes
    /// on where that was saved; a state of another query is refused.
    pub fn keep(&self, run: Run, keeping: Keeping) -> Result<Kept, Error> {
        let Keeping {
            mut place,
            state,
            mut every,
            each_commit,
            rebuild,
            reader,
            options,
            final_rows,
        } = keeping;
        if each_commit {
            every = Duration::ZERO;
        }
        // The whole value is kept only for a place that is written anew from
        // it after a restart.
        let list = matches!(self.ty().kind, Kind::List(_));
        let shape = Shape {
            ty: self.ty().clone(),
            key: self.row_key(),
            grows: final_rows || list && self.view(false)?.rows_only_come(),
        };
        let positioned = place.holds_positions(&shape);
        if final_rows && state.is_some() && !positioned {
            return Err(session_error(
                "final rows go on after a restart only into a place that holds positions, \
                 as a file of lines",
            ));
        }
        let mut view = self.engine(final_rows)?;
        let keeps = state.is_some();
        let reader = reader.as_deref().map(|reader| (reader, keeps));
        let Some(mut store) = state else {
            let mut following = self.follow_view(view, run, None, final_rows, reader, false)?;
            if each_commit {
                following.every_commit();
            }
            // What it holds already is replaced: nothing is saved to go on from.
            place.begin(following.shape())?;
            return Ok(Kept {
                following,
                place,
                saved: None,
                buffered: None,
                good: None,
                rows: None,
                positioned,
                ready: false,
                broken: false,
                committed: false,
                time: None,
            });
        };

        // What was saved, taken apart or thrown away.
        let mut identity = identity(self, view.view(), &options)?;
        if final_rows {
            identity.insert(
                1,
                ("rows given".to_string(), "once, when final".to_string()),
            );
        }
        let kind = match positioned {
            true => "holds positions",
            false => "is written whole",
        };
        identity.insert(1, ("kind of place".to_string(), kind.to_string()));
        let mut entries = store.load()?;
        let found = entries
            .iter()
            .position(|(node, _, _)| node == VIEW)
            .map(|at| entries.swap_remove(at).2);
        let meta = match &found {
            Some(bytes) if !rebuild => {
                let meta = Meta::read(bytes).ok_or_else(|| {
                    start_over("the state is of another version of nql, or is damaged")
                })?;
                if let Some(differs) = difference(&meta.identity, &identity) {
                    return Err(start_over(format!(
                        "the state belongs to another view: {differs}"
                    )));
                }
                Some(meta)
            }
            _ => {
                let all = entries.drain(..).map(|(node, key, _)| (node, key));
                let view = found.iter().map(|_| (VIEW.to_string(), Vec::new()));
                let removed = all.chain(view).map(|(node, key)| maintain::Entry {
                    node,
                    key,
                    value: None,
                });
                store.commit(removed.collect())?;
                None
            }
        };
        let mut remembered: HashMap<String, Vec<(Value, Value)>> = HashMap::new();
        let mut result = SavedResult::default();
        if meta.is_some() {
            let mut of_view = Vec::new();
            let (saved, entries): (Vec<_>, Vec<_>) =
                entries.into_iter().partition(|e| e.0.starts_with(RESULT));
            let damaged = || start_over("the state is damaged: a row of the result");
            result = SavedResult::load(saved).ok_or_else(damaged)?;
            for (node, key, value) in entries {
                let Some(log) = node.strip_prefix(MEMORY) else {
                    of_view.push((node, key, value));
                    continue;
                };
                let key = decode(&key, Reader::value);
                let value = decode(&value, Reader::value);
                let (Some(key), Some(value)) = (key, value) else {
                    return Err(start_over("the state is damaged: an id of a source"));
                };
                remembered
                    .entry(log.to_string())
                    .or_default()
                    .push((key, value));
            }
            view.load(of_view)?;
        }
        view.note_changes();

        let resume = meta.as_ref().map(|meta| Resume {
            positions: meta.positions.clone().unwrap_or(Value::Null),
            remembered,
        });
        let mut following = self.follow_view(view, run, resume, final_rows, reader, true)?;
        if each_commit {
            following.every_commit();
        }
        let at = place.begin(following.shape())?;

        // Where the place is, and what brings it to where the state is.
        let written = meta.as_ref().map(Meta::write).unwrap_or_default();
        let meta_positions = meta.as_ref().and_then(|meta| meta.given.now.as_ref());
        let meta_positions = meta_positions.map(of_logs);
        let meta = meta.unwrap_or_else(|| Meta {
            identity,
            name: new_name(),
            ..Meta::default()
        });
        // A place that holds positions is where the state left it, or one
        // commit before that; anything else is not this view's.
        let mut ready = false;
        if let Some(now) = meta.given.now.as_ref().filter(|_| positioned) {
            if !same(at.as_ref(), Some(now)) {
                if !same(at.as_ref(), meta.given.before.as_ref()) {
                    return Err(start_over(
                        "the place is not where the state left it: it was changed or replaced",
                    ));
                }
                match &meta.given.change {
                    Some(Change::Set(value)) => place.reset(value, now)?,
                    change => place.apply(change.as_ref(), now)?,
                }
            }
            ready = true;
        }
        let rows = meta.rows;
        Ok(Kept {
            following,
            place,
            saved: Some(Saved {
                store,
                meta,
                written,
                every,
                committed: Instant::now(),
                behind: false,
                found_at: at,
                result: (!positioned).then_some(result),
            }),
            buffered: None,
            good: meta_positions,
            rows,
            positioned,
            ready,
            broken: false,
            committed: false,
            time: None,
        })
    }
}

impl Kept {
    /// Whether the state and the place have been written since this began: a
    /// state started anew then holds what to go on from.
    pub fn committed(&self) -> bool {
        self.committed
    }

    /// Whether an error in the result would never go again.
    pub fn errors_stay(&self) -> bool {
        self.following.errors_stay()
    }

    /// The rows of a result that is a list; None for another, and until it has
    /// been given.
    pub fn rows(&self) -> Option<usize> {
        self.rows
    }

    /// Takes a step, and writes what is due.
    pub fn next(&mut self, wait: Duration) -> Result<Moved, Error> {
        let moved = self.following.next(wait)?;
        self.time = self.time.max(moved.time);
        if let Some(change) = &moved.change {
            self.rows = count(self.rows, change);
        }
        let Some(saved) = &mut self.saved else {
            self.pass_on(&moved)?;
            self.place.idle()?;
            return Ok(moved);
        };
        if moved.positions.is_some() {
            saved.behind = true;
            if moved.error.is_none() {
                self.good = moved.positions.clone();
            }
        }
        let due = saved.behind && (moved.ended || saved.committed.elapsed() >= saved.every);
        if let Some(change) = &moved.change {
            if let Some(result) = &mut saved.result {
                let lost = |e| session_error(format!("the result: {e}"));
                result.apply(change).map_err(lost)?;
            }
            self.buffered = match self.buffered.take() {
                Some(earlier) => earlier.then(change.clone()),
                None => Some(change.clone()),
            };
        }
        if due {
            self.write()?;
        }
        self.place.idle()?;
        Ok(moved)
    }

    /// Without a state: the step's change goes on at once.
    fn pass_on(&mut self, moved: &Moved) -> Result<(), Error> {
        let at = moved.positions.as_ref().filter(|_| moved.error.is_none());
        let Some(at) = at else {
            return Ok(());
        };
        self.place.at_time(moved.time);
        match &moved.change {
            Some(Change::Set(value)) if !self.ready => {
                self.place.reset(value, at)?;
                self.ready = true;
            }
            change if self.ready => self.place.apply(change.as_ref(), at)?,
            _ => return Ok(()),
        }
        self.following.stored();
        Ok(())
    }

    fn write(&mut self) -> Result<(), Error> {
        self.broken = true;
        self.place.at_time(self.time.take());
        self.commit()?;
        self.broken = false;
        self.committed = true;
        Ok(())
    }

    /// The state, then the place, then the logs.
    fn commit(&mut self) -> Result<(), Error> {
        let Some(saved) = &mut self.saved else {
            return Ok(());
        };
        let positions = self.following.positions();
        let view = self.following.view_mut();
        let failing = view.is_error();
        let mut change = self.buffered.take();

        // A place without positions that holds no value of this view is given
        // the whole one. A place with them has its value from the first change,
        // which sets the whole.
        let anew = !self.positioned && !self.ready && !failing;
        if anew {
            let result = saved.result.as_ref().and_then(SavedResult::value);
            change = result.map(|value| Change::Set(value.clone()));
        }
        // While the result is an error such a place gets nothing: what was
        // gathered is a change of a value it has not been given.
        if failing && !self.positioned && !self.ready {
            change = None;
        }

        let meta = &mut saved.meta;
        let good = self.good.clone().unwrap_or_else(|| positions.clone());
        let moved = self.ready && !failing && {
            let given = meta.given.now.as_ref().map(of_logs);
            !same(given.as_ref(), Some(&good))
        };
        let give = (change.is_some() || moved).then(|| {
            meta.count += 1;
            let token = Value::Text(format!("{}:{}", meta.name, meta.count).into());
            let mut at = match &good {
                Value::Object(logs) => logs
                    .iter()
                    .map(|(name, at)| (name.to_string(), at.clone()))
                    .collect::<Vec<_>>(),
                _ => Vec::new(),
            };
            at.push((COMMIT.to_string(), token));
            Value::Object(Arc::new(Object::from_pairs(at)))
        });
        if let Some(now) = &give {
            // A place without positions is never given a change again.
            let kept = change.clone().filter(|_| self.positioned);
            meta.given = Given {
                before: meta.given.now.take().or_else(|| saved.found_at.clone()),
                now: Some(now.clone()),
                change: kept,
            };
        }
        meta.positions = Some(positions);
        meta.rows = self.rows;
        meta.written = Some(now());

        let mut entries = view.changes();
        if let Some(result) = &mut saved.result {
            entries.extend(result.changes());
        }
        // What the logs gave to be kept, the last of each key.
        let remembered = self.following.take_remembered().into_iter();
        let remembered: BTreeMap<(String, Vec<u8>), Option<Vec<u8>>> = remembered
            .map(|(log, key, value)| {
                let value = value.map(|value| encode(|w| w.value(&value)));
                let key = encode(|w| w.value(&key));
                ((format!("{MEMORY}{log}"), key), value)
            })
            .collect();
        let remembered = remembered.into_iter();
        entries.extend(remembered.map(|((node, key), value)| maintain::Entry { node, key, value }));
        let written = meta.write();
        if written != saved.written {
            entries.push(maintain::Entry {
                node: VIEW.to_string(),
                key: Vec::new(),
                value: Some(written.clone()),
            });
        }
        saved.store.commit(entries)?;
        saved.written = written;
        saved.committed = Instant::now();
        saved.behind = false;

        if let Some(now) = &give {
            match &change {
                Some(Change::Set(value)) if !self.ready => self.place.reset(value, now)?,
                change => self.place.apply(change.as_ref(), now)?,
            }
            self.ready = true;
        }
        self.following.stored();
        Ok(())
    }

    /// Writes what is held back, the state's and the place's.
    pub fn finish(mut self) -> Result<Option<Written>, Error> {
        let behind = self.saved.as_ref().is_some_and(|saved| saved.behind);
        // What a failed step left is of no position: nothing of it is saved.
        if behind && !self.broken && !self.following.is_broken() {
            self.write()?;
        }
        if !self.ready {
            return Ok(None);
        }
        Ok(Some(self.place.finish()?))
    }
}
