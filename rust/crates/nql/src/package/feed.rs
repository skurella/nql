//! A source that changes: what a reader says of the log its changes are in, and
//! what a log gives.
//!
//! A reader gives a [`Feed`]. Opening its [`Log`] gives [`Commits`]: first the
//! rows there are, as changes, then what happens to them, each [`Commit`] with
//! the position to go on from after it.

use std::sync::Arc;
use std::time::Duration;

use super::{Result, Run};
use crate::change::{Change, Key as Id};
use crate::types::time::Timestamp;
use crate::types::value::Value;

/// How the rows of one reader change.
#[derive(Clone)]
pub struct Feed {
    /// The log its changes are in. Readers that share one (`Arc::ptr_eq`)
    /// change together: a transaction over several tables is one commit.
    pub log: Arc<dyn Log>,
    /// What the log calls these rows: a table's name.
    pub table: String,
    pub names: Names,
    /// Rows only ever come, each after those there are: a file, a topic of one
    /// partition.
    pub grows: bool,
    /// Rows only ever come and never change, though not each after those
    /// there are: a topic of several partitions.
    pub appends: bool,
}

/// What names a row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Names {
    /// The log says: an offset. Its changes come as ids.
    Given,
    /// The values of these fields: a primary key.
    Fields(Vec<String>),
    /// The row itself; equal rows are told apart by a number.
    Whole,
}

/// One table a log is opened for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wanted {
    pub table: String,
    /// The stored fields used; others may be null. None: all of them.
    pub fields: Option<Vec<String>>,
}

/// One log: a replication slot, a file, a topic.
pub trait Log: Send + Sync {
    /// Without a position: the rows there are, as changes, then what happens to
    /// them. With one, from a [`Commit`] of the same log: what happened after
    /// it. Fails, saying so, where the log no longer goes back that far.
    fn open(&self, tables: &[Wanted], from: Option<&Value>, run: &Run) -> Result<Box<dyn Commits>>;

    /// `open` for a reader that keeps a state: what a restart needs beside the
    /// position may be given entry by entry ([`Commits::remembered`]) instead
    /// of in it. `kept` is what was given so before `from`.
    fn open_keeping(
        &self,
        tables: &[Wanted],
        from: Option<&Value>,
        _kept: Vec<(Value, Value)>,
        run: &Run,
    ) -> Result<Box<dyn Commits>> {
        self.open(tables, from, run)
    }

    /// How far `from`, a position of these tables, is behind what there is
    /// now, as `12 records`; None where it cannot be said cheaply.
    fn behind(&self, _tables: &[Wanted], _from: &Value) -> Result<Option<String>> {
        Ok(None)
    }

    /// `from` as a person is shown it: without what only the log reads.
    fn shown(&self, from: &Value) -> Value {
        from.clone()
    }

    /// One line for `explain`.
    fn describe(&self) -> String;

    /// The log as `reader`, a view's name, reads it, where the server keeps
    /// something for each reader, as a replication slot. `keeps`: the reader
    /// goes on after a restart. None: every reader reads it alike.
    fn for_reader(&self, _reader: &str, _keeps: bool) -> Option<Arc<dyn Log>> {
        None
    }

    /// The name of what the server keeps for the reader of this log until it
    /// is told to forget, where it keeps anything.
    fn holds(&self) -> Option<String> {
        None
    }

    /// What the server keeps for readers of nq that nobody reads from now:
    /// each as its name and what drops it.
    fn left(&self) -> Result<Vec<(String, String)>> {
        Ok(Vec::new())
    }
}

/// The commits of an open log, in order.
pub trait Commits: Send {
    /// What there is now, waiting up to `wait` for something. A commit of no
    /// changes: nothing came. When the run is cancelled, it ends with
    /// `Err(PackageError::cancelled())`.
    fn next(&mut self, wait: Duration) -> Result<Commit>;

    /// No row will come with an event time before this, in the tables the log
    /// was opened for: none where nothing says so.
    fn watermark(&self) -> Option<Timestamp> {
        None
    }

    /// Of a log opened by [`Log::open_keeping`]: the entries to keep beside the
    /// position that differ since this was last asked, up to the last commit;
    /// None: the entry is gone.
    fn remembered(&mut self) -> Vec<(Value, Option<Value>)> {
        Vec::new()
    }

    /// Everything up to `position` is stored by whoever needs it: the log may
    /// forget it.
    fn stored(&mut self, _position: &Value) -> Result<()> {
        Ok(())
    }
}

/// Changes that happen at once.
#[derive(Debug, Default)]
pub struct Commit {
    /// Each with the index of its table among those the log was opened for.
    pub changes: Vec<(usize, TableChange)>,
    /// Where to go on from: an opaque value, plain JSON-like, as a `dynamic`
    /// one. None in the middle of the first rows, from where one cannot go on.
    pub position: Option<Value>,
    /// When the source committed it, where it says.
    pub time: Option<Timestamp>,
    /// Whether nothing more was there.
    pub caught_up: bool,
    /// Whether no more will ever come: a pipe that closed.
    pub ended: bool,
}

/// What happened to one table.
#[derive(Clone, Debug, PartialEq)]
pub enum TableChange {
    /// New rows after those there are, with their ids, of the partition
    /// `part`: 0 where there are none.
    Append { part: i64, rows: Vec<(Id, Value)> },
    /// Changes of rows, in order.
    Rows(Vec<RowChange>),
    /// All rows are gone.
    Clear,
    /// A change of the whole value, made elsewhere.
    Change(Change),
}

/// What happened to one row, named by what [`Names`] says.
#[derive(Clone, Debug, PartialEq)]
pub enum RowChange {
    Insert(Value),
    Update {
        /// The row before, where the log has it. Where `unchanged` has fields
        /// and the row's name changed, at least the fields that named it.
        before: Option<Value>,
        after: Value,
        /// The places of the fields the log did not send because they are as
        /// they were; they are null in `after`. Whoever keeps the row keeps
        /// their values.
        unchanged: Vec<usize>,
    },
    /// The row, or at least the fields that name it, the others null.
    Delete(Value),
    /// The row as it now is, whether or not one of its name is there: of a log
    /// that may give a change again, or whose first changes of a row are gone.
    /// Only where [`Names::Fields`] name the rows.
    Put {
        /// The row before, where the log has it: where it had another name,
        /// there is no row of that name now.
        before: Option<Value>,
        after: Value,
        /// As in `Update`; where no row is there to have their values, they
        /// are error values.
        unchanged: Vec<usize>,
    },
    /// There is no row of this name now, whether or not there was one. As
    /// `Delete`, at least the fields that name it.
    Discard(Value),
}
