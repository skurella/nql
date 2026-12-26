//! What a view reads, and what its changes make of each.

use std::sync::Arc;

use super::motion::Motion;
use super::rows::{named, row_changes};
use super::save::Noted;
use crate::change::{apply, diff, Change, Entry, Held, Key, ListChange, Rows};
use crate::error::ExecutionError;
use crate::exec::read::address;
use crate::exec::Executor;
use crate::package::{Feed, Reader, Request, Source, TableChange};
use crate::plan::catalog::SchemaCatalog;
use crate::types::element::Kind;
use crate::types::ty::{strip, NqlType};
use crate::types::value::Value;

/// One of the things a view reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SourceId(pub usize);

/// What a source is, for whoever brings its changes.
#[derive(Clone, Copy)]
pub struct SourceInfo<'v> {
    pub id: SourceId,
    /// The catalog's name, or the link's.
    pub name: &'v str,
    /// The type of its whole value.
    pub ty: &'v NqlType,
    /// The type of a row of it, where it is a list; otherwise `ty`.
    pub row: &'v NqlType,
    /// Where its changes come from, if its reader says.
    pub feed: Option<&'v Feed>,
    /// One that reads it.
    pub reader: &'v Arc<dyn Reader>,
}

/// What happened to a source since the last step.
///
/// In the first step, `Value` or a `Change` that sets the whole says what a
/// source holds at the start, and `Table` what happens to it from no rows, so
/// that it is not read; another `Change` changes what is read, and a source
/// not given is read. So a fed source that is to start empty is given no rows.
#[derive(Clone)]
#[non_exhaustive]
pub enum SourceChange {
    /// A change of its whole value.
    Change(Change),
    /// What it holds now; the view finds what differs.
    Value(Held),
    /// What a commit of its log holds: rows, which the view names as the feed
    /// says.
    Table(TableChange),
}

impl std::fmt::Debug for SourceChange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SourceChange::Change(change) => write!(f, "Change({change:?})"),
            SourceChange::Value(value) => write!(f, "Value({value:?})"),
            SourceChange::Table(change) => write!(f, "Table({change:?})"),
        }
    }
}

pub(super) struct SourceState {
    pub name: String,
    pub ty: NqlType,
    /// For saving: what of `value` differs from what was saved.
    pub noted: Option<Noted>,
    feed: Option<Feed>,
    /// The readers that read it, all of one table.
    readers: Vec<Arc<dyn Reader>>,
    pub value: Held,
    /// The value when the step started.
    pub before: Held,
    pub change: Option<Change>,
    pub motion: Motion,
    /// Its rows are dropped after each step: they only come, and nothing
    /// asks for one again.
    pub drops: bool,
    /// The last place of a row that came, where rows only come after it.
    last: Option<Key>,
}

impl SourceState {
    pub fn reader(&self) -> &Arc<dyn Reader> {
        &self.readers[0]
    }

    /// Refuses a change that the source's motion says cannot come, on which
    /// what was dropped depends.
    fn follow_motion(&mut self, change: &Change) -> Result<(), ExecutionError> {
        let refuse = |what: &str| Err(ExecutionError(format!("source '{}': {what}", self.name)));
        if !self.motion.changes() {
            return refuse("changed, though nothing said it would");
        }
        if !self.motion.only_come() {
            return Ok(());
        }
        let Change::List(list) = change else {
            return refuse("its value is replaced, though its rows only come");
        };
        // A log that says its rows may come in any order of arrival, as a topic
        // that gets another partition, is taken at its word though it had
        // one: what reads the list takes a row wherever it comes.
        let appends = self.feed.as_ref().is_some_and(|feed| feed.appends);
        let grows = !self.motion.rows().anywhere && !appends;
        let mut last = self.last.clone();
        for (id, entry) in list.entries() {
            let Entry::Insert { place, .. } = entry else {
                return refuse("a row changes or goes, though its rows only come");
            };
            let place = place.as_ref().unwrap_or(id);
            if grows && self.last.as_ref().is_some_and(|before| place <= before) {
                return refuse("a row comes before the last, though it only grows");
            }
            if last.as_ref().is_none_or(|last| place > last) {
                last = Some(place.clone());
            }
        }
        self.last = last;
        Ok(())
    }

    /// Takes rows out without a change.
    pub fn forget(&mut self, ids: Vec<Key>) -> Result<(), ExecutionError> {
        let Held::List(rows) = &self.value else {
            return Ok(());
        };
        let ids = ids.into_iter().filter(|id| rows.get(id).is_some());
        let mut entries: Vec<(Key, Entry)> = ids.map(|id| (id, Entry::Remove)).collect();
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        let Some(change) = ListChange::build(entries) else {
            return Ok(());
        };
        self.value = apply(&self.value, &change).map_err(|e| self.error(e.to_string()))?;
        self.before = self.value.clone();
        if let Some(noted) = &mut self.noted {
            noted.note(&change);
        }
        Ok(())
    }

    /// Rows that came at these places, which the source does not keep.
    pub fn arrived(&mut self, places: &[Key]) -> Result<(), ExecutionError> {
        let grows = !self.motion.rows().anywhere;
        let mut last = self.last.take();
        for place in places {
            if grows && last.as_ref().is_some_and(|before| place <= before) {
                return Err(self.error("a row comes before the last, though it only grows".into()));
            }
            if last.as_ref().is_none_or(|last| place > last) {
                last = Some(place.clone());
            }
        }
        self.last = last;
        self.before = self.value.clone();
        self.change = None;
        Ok(())
    }

    pub fn info(&self, id: SourceId) -> SourceInfo<'_> {
        SourceInfo {
            id,
            name: &self.name,
            ty: &self.ty,
            row: self.row_type(),
            feed: self.feed.as_ref(),
            reader: &self.readers[0],
        }
    }

    fn row_type(&self) -> &NqlType {
        match self.ty.kind {
            Kind::List(_) => strip(&self.ty, 1),
            _ => &self.ty,
        }
    }

    /// `executor`, reading `value` in place of this source.
    pub fn given<'a>(&self, executor: Executor<'a>, value: &Held) -> Executor<'a> {
        let value = value.to_value();
        self.readers.iter().fold(executor, |executor, reader| {
            executor.with_source(address(reader), value.clone())
        })
    }

    /// What it holds before any row: no rows, or a null.
    pub fn empty(&self) -> Held {
        match self.ty.kind {
            Kind::List(_) => Held::List(Rows::from_keyed([])),
            _ => Held::Value(Value::Null),
        }
    }

    /// What the source holds, read now; the rows of a fed one named as its
    /// feed says.
    pub fn read(&self, catalog: &SchemaCatalog) -> Result<Held, ExecutionError> {
        let source = Source {
            ty: self.ty.clone(),
            reader: self.readers[0].clone(),
        };
        let value = Executor::new(catalog).scan(&source, &Request::default())?;
        match (&self.feed, value) {
            (Some(feed), Value::List(rows)) => {
                let rows = named(&feed.names, self.row_type(), rows);
                rows.map(Held::List).map_err(|e| self.error(e))
            }
            (_, value) => Ok(Held::new(value, &self.ty)),
        }
    }

    fn error(&self, message: String) -> ExecutionError {
        ExecutionError(format!("source '{}': {message}", self.name))
    }

    /// Makes the change, composing it with those of this step so far.
    fn change(&mut self, change: SourceChange, first: bool) -> Result<(), ExecutionError> {
        let change = match change {
            SourceChange::Change(change) | SourceChange::Table(TableChange::Change(change)) => {
                Some(change)
            }
            // A value that is not a list is cleared to null.
            SourceChange::Table(TableChange::Clear) if !matches!(self.ty.kind, Kind::List(_)) => {
                Some(Change::Set(Held::Value(Value::Null)))
            }
            SourceChange::Value(value) if first => {
                self.last = last_place(&value);
                self.value = value;
                self.before = self.value.clone();
                None
            }
            SourceChange::Value(_) if self.drops => {
                return Err(self.error("given whole, though its rows only come".to_string()));
            }
            SourceChange::Value(value) => diff(&self.value, &value),
            SourceChange::Table(change) => {
                let feed = self.feed.as_ref();
                let names = feed.map(|feed| (feed.table.as_str(), &feed.names));
                row_changes(&self.value, names, self.row_type(), change)
                    .map_err(|e| self.error(e))?
            }
        };
        let Some(change) = change else {
            return Ok(());
        };
        self.follow_motion(&change)?;
        self.value = apply(&self.value, &change).map_err(|e| self.error(e.to_string()))?;
        if let Some(noted) = &mut self.noted {
            noted.note(&change);
        }
        self.change = match self.change.take() {
            Some(earlier) => earlier.then(change),
            None => Some(change),
        };
        Ok(())
    }
}

/// The last place of a list.
fn last_place(value: &Held) -> Option<Key> {
    match value {
        Held::List(rows) => rows.last().map(|(_, place, _)| place),
        _ => None,
    }
}

/// The sources of a view being made.
#[derive(Default)]
pub(super) struct Sources(pub Vec<SourceState>);

impl Sources {
    /// The source read by `reader`: one per table of a log, and otherwise one
    /// per reader.
    pub fn register(&mut self, name: &str, ty: &NqlType, reader: &Arc<dyn Reader>) -> SourceId {
        let feed = reader.feed();
        // One reader is one source, though it may make its log anew each time
        // it is asked; two readers are one where they share a log's table.
        let same = |state: &SourceState| {
            let mut readers = state.readers.iter();
            let one_log = match (&state.feed, &feed) {
                (Some(a), Some(b)) => Arc::ptr_eq(&a.log, &b.log) && a.table == b.table,
                _ => false,
            };
            one_log || readers.any(|other| address(other) == address(reader))
        };
        if let Some(index) = self.0.iter().position(same) {
            let readers = &mut self.0[index].readers;
            if !readers.iter().any(|r| address(r) == address(reader)) {
                readers.push(reader.clone());
            }
            return SourceId(index);
        }
        let nothing = Held::Value(Value::Null);
        self.0.push(SourceState {
            name: name.to_string(),
            ty: ty.clone(),
            feed,
            readers: vec![reader.clone()],
            value: nothing.clone(),
            before: nothing,
            change: None,
            noted: None,
            motion: Motion::leaf(false),
            drops: false,
            last: None,
        });
        SourceId(self.0.len() - 1)
    }
}

/// Brings each source to what it holds now, keeping what it held before.
pub(super) fn take(
    sources: &mut [SourceState],
    catalog: &SchemaCatalog,
    changes: Vec<(SourceId, SourceChange)>,
    first: bool,
) -> Result<(), ExecutionError> {
    // At the start a source is what it is said to be, or no rows for a log's
    // changes to add to, or else read.
    if first {
        for (index, state) in sources.iter_mut().enumerate() {
            let given = changes.iter().find(|(id, _)| id.0 == index);
            state.value = match given.map(|(_, change)| change) {
                Some(SourceChange::Value(_)) => continue,
                Some(
                    SourceChange::Change(Change::Set(value))
                    | SourceChange::Table(TableChange::Change(Change::Set(value))),
                ) => value.clone(),
                Some(SourceChange::Table(change)) if !matches!(change, TableChange::Change(_)) => {
                    state.empty()
                }
                _ => state.read(catalog)?,
            };
            state.last = last_place(&state.value);
        }
    }
    for state in sources.iter_mut() {
        state.before = state.value.clone();
        state.change = None;
    }

    for (id, change) in changes {
        let Some(state) = sources.get_mut(id.0) else {
            return Err(ExecutionError(format!("no source {}", id.0)));
        };
        state.change(change, first)?;
    }
    Ok(())
}
