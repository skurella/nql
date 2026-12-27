//! The package API: what a package gives NQL, and what NQL asks of it.
//!
//! A [`Package`] is a file format, a database or a program's own values. It has
//! primitive types and functions of its own, opens [`Source`]s, and may create
//! [`Writer`]s. All data comes in through one interface, [`Reader`]: asked for
//! some keys, it gives the rows of each. A source is read with one empty key; a
//! link ([`Record::link`]) with the values of some fields of its row.
//!
//! A source that changes says so ([`Reader::feed`]), and a package that can
//! keep a value current gives a [`Replica`] ([`Package::keep`]).
//!
//! `rust/PACKAGES_PLAN.md` explains the design.

mod atomic;
mod batch;
pub mod clock;
mod facts;
mod feed;
pub mod files;
mod function;
mod late;
mod lines;
mod options;
mod record;
mod replica;
mod request;
mod state;
pub mod testing;

use std::any::Any;
use std::collections::HashMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub use crate::change::{Change, Held, Key as Id};
pub use atomic::AtomicFile;
pub use batch::{Batch, Batches, BATCH_ROWS};
pub(crate) use facts::set_aside_up_to;
pub use facts::{length, Aside, Clock, Counts, Facts};
pub use feed::{Commit, Commits, Feed, Log, Names, RowChange, TableChange, Wanted};
pub use function::{function, FunctionBuilder};
pub use lines::{Lines, Unpack};
pub use options::{expand_environment, one_or_many, redact, Options};
pub use record::{field, list, optional, primitive, record, LinkDef, Links, Record};
pub use replica::{Positions, Replica, Rewritten, Shape};
pub use request::{Accept, Aggregation, Direction, Limit, Part, Request, RowExpr};
pub use state::{state_shape, Replicated, StateStore};

pub use crate::plan::functions::ScalarFunction;
use crate::types::element::PrimitiveType;
use crate::types::ty::NqlType;
use crate::types::value::Value;

/// What a package author needs in scope.
pub mod prelude {
    pub use super::ScalarFunction;
    pub use super::{
        field, list, optional, primitive, record, Accept, AtomicFile, Batch, Batches, Change,
        Commit, Commits, Context, Direction, Feed, Held, Id, Key, Limit, Log, Manifest, Names,
        OptionDoc, Options, Package, PackageError, Part, Positions, Reader, Record, Replica,
        Request, Result, RowChange, RowExpr, Run, Shape, Source, TableChange, Wanted, Writer,
        Written,
    };
    pub use crate::types::domain::{Domain, Storage};
    pub use crate::types::element::{FieldDef, Kind, PrimitiveType, StructType};
    pub use crate::types::ty::NqlType;
    pub use crate::types::value::Value;
}

/// Why a package could not do what it was asked: a file that is not there, a
/// refused connection, a malformed line. It ends the query, unlike an error
/// *value*, which only matters where the result holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageError(pub Box<str>, Option<Cause>);

// Deep values are read by recursion that returns this: no larger than a text.
const _: () = assert!(size_of::<PackageError>() <= size_of::<String>());

/// What one who tries again is to know of a failure; nothing is said of one
/// that may or may not pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    /// Someone else's write stands in the way, which ends by itself.
    Busy,
    /// What is to be reached does not answer: it may, later.
    Away,
    /// Going on would be wrong: trying again meets the same.
    Refused,
    /// Refused, and starting over is what goes on.
    StartOver,
}

impl PackageError {
    pub fn new(message: impl Into<String>) -> PackageError {
        PackageError(message.into().into_boxed_str(), None)
    }

    /// This error, known to be of `cause`.
    pub fn because(mut self, cause: Cause) -> PackageError {
        self.1 = Some(cause);
        self
    }

    pub fn cause(&self) -> Option<Cause> {
        self.1
    }

    /// What a read ends with when its run is cancelled.
    pub fn cancelled() -> PackageError {
        PackageError::new("cancelled")
    }

    /// This error, saying first what was being done: `reading a.json: …`.
    pub fn while_(self, doing: impl fmt::Display) -> PackageError {
        PackageError(format!("{doing}: {}", self.0).into(), self.1)
    }
}

impl fmt::Display for PackageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PackageError {}

impl From<std::io::Error> for PackageError {
    fn from(error: std::io::Error) -> PackageError {
        PackageError::new(error.to_string())
    }
}

pub type Result<T> = std::result::Result<T, PackageError>;

/// A package's name, what it is, and how a location or a file finds it.
#[derive(Clone, Debug, Default)]
pub struct Manifest {
    /// Its name in a configuration and before its types: `postgres`.
    pub name: String,
    pub summary: String,
    /// The schemes of the locations it opens: `postgres` in `postgres://…`.
    pub schemes: Vec<String>,
    /// The file extensions it opens and creates: `parquet`.
    pub extensions: Vec<String>,
    pub options: Vec<OptionDoc>,
    /// Whether it opens sources and creates writers.
    pub reads: bool,
    pub writes: bool,
}

/// One option, as `nq packages` shows it.
#[derive(Clone, Debug)]
pub struct OptionDoc {
    pub name: String,
    pub summary: String,
}

impl Manifest {
    /// A package that only reads; `.writes()` for one that also writes.
    pub fn new(name: &str, summary: &str) -> Manifest {
        Manifest {
            name: name.to_string(),
            summary: summary.to_string(),
            reads: true,
            ..Manifest::default()
        }
    }

    pub fn schemes(mut self, schemes: &[&str]) -> Manifest {
        self.schemes = schemes.iter().map(|s| s.to_string()).collect();
        self
    }

    pub fn extensions(mut self, extensions: &[&str]) -> Manifest {
        self.extensions = extensions.iter().map(|s| s.to_string()).collect();
        self
    }

    pub fn option(mut self, name: &str, summary: &str) -> Manifest {
        self.options.push(OptionDoc {
            name: name.to_string(),
            summary: summary.to_string(),
        });
        self
    }

    pub fn writes(mut self) -> Manifest {
        self.writes = true;
        self
    }
}

/// What the session tells a package that opens a source.
pub struct Context<'a> {
    /// Reads a type written in NQL, as `list(struct(id: int, user: dynamic))`,
    /// with the session's type names.
    pub parse_type: &'a dyn Fn(&str) -> Result<NqlType>,
    /// The name the source is opened as; empty outside a session.
    pub name: &'a str,
}

impl<'a> Context<'a> {
    pub fn new(parse_type: &'a dyn Fn(&str) -> Result<NqlType>) -> Context<'a> {
        Context {
            parse_type,
            name: "",
        }
    }

    /// `new` for a source opened as `name`.
    pub fn named(mut self, name: &'a str) -> Context<'a> {
        self.name = name;
        self
    }
}

impl Context<'static> {
    /// Outside a session: no type can be read.
    pub fn none() -> Context<'static> {
        Context {
            parse_type: &|text| {
                Err(PackageError::new(format!(
                    "no parser for the type {text:?}"
                )))
            },
            name: "",
        }
    }
}

/// A package: static, one per program. What must be opened, such as a
/// connection, is a [`Source`] or a [`Writer`] it gives.
pub trait Package: Send + Sync {
    fn manifest(&self) -> Manifest;

    /// The primitive types a query can name, `postgres.int4`.
    fn types(&self) -> Vec<PrimitiveType> {
        Vec::new()
    }

    /// For a package whose sources bring types of their own, such as a
    /// database's enums: what to say of where those are known, after "no type
    /// 'x' in package 'p'".
    fn source_types(&self) -> Option<&str> {
        None
    }

    /// The functions a query can call besides the standard ones, declared with
    /// [`function`]. A name that is taken is refused.
    fn functions(&self) -> Vec<ScalarFunction> {
        Vec::new()
    }

    /// The type written `text`, for types that take parameters:
    /// `numeric(10,2)`. A configuration names them.
    fn type_named(&self, text: &str) -> Option<PrimitiveType> {
        self.types().into_iter().find(|t| t.name() == text)
    }

    /// Whether this package opens `location`, for one whose scheme and
    /// extension do not say: a directory that holds `.git`.
    fn recognizes(&self, _location: &str) -> bool {
        false
    }

    /// Opens a source. It reads what it needs to know the type (a database's
    /// schema, a file's header), not the data. The location `-` is standard
    /// input.
    fn open(&self, _options: Options, _context: &Context) -> Result<Source> {
        Err(PackageError::new(format!(
            "package '{}' does not read",
            self.manifest().name
        )))
    }

    /// Creates somewhere to write a query's result to.
    fn create(&self, _options: Options) -> Result<Box<dyn Writer>> {
        Err(PackageError::new(format!(
            "package '{}' does not write",
            self.manifest().name
        )))
    }

    /// Somewhere a value is kept current.
    fn keep(&self, _options: Options) -> Result<Box<dyn Replica>> {
        Err(PackageError::new(format!(
            "package '{}' does not keep values current",
            self.manifest().name
        )))
    }
}

/// A typed value, read when a query needs it: a list of rows where `ty` is a
/// list, else one row, the value itself.
#[derive(Clone)]
pub struct Source {
    pub ty: NqlType,
    pub reader: Arc<dyn Reader>,
}

impl Source {
    pub fn new(ty: NqlType, reader: impl Reader + 'static) -> Source {
        Source {
            ty,
            reader: Arc::new(reader),
        }
    }

    /// A value that is already in memory.
    pub fn value(ty: NqlType, value: Value) -> Source {
        Source::new(ty, Constant { value, from: None })
    }

    /// A value already in memory that was read from `from`, a file's path,
    /// which the plan says.
    pub fn loaded(ty: NqlType, value: Value, from: impl Into<String>) -> Source {
        let from = Some(from.into());
        Source::new(ty, Constant { value, from })
    }
}

impl fmt::Debug for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Source").finish_non_exhaustive()
    }
}

/// The values of a link's `on` fields, in order; empty for a source.
pub type Key = Vec<Value>;

/// Where data comes from.
pub trait Reader: Send + Sync {
    /// The rows of every one of `keys`, in batches. `keys` are distinct and hold
    /// no null and no error. `request` is empty, or one this reader accepted;
    /// its `fields` include the `on` fields of every link the plan reads from
    /// these rows. When `run` is cancelled, the read ends with
    /// `Err(PackageError::cancelled())`, never as if it had no more rows.
    fn read(&self, keys: &[Key], request: &Request, run: &Run) -> Result<Batches>;

    /// Whether this reader can do `request` itself. The planner asks while it
    /// builds the plan, starting with little and adding to what was accepted:
    /// the filter first, then the order, the limit or the aggregate, and last
    /// the fields.
    ///
    /// `Exactly` means the result is the one NQL gives on the rows whole, in
    /// memory: nulls, error values, order and text comparison included (see
    /// [`Request`]). Where that depends on the data, as whether a column holds
    /// error values, answer for what the data may hold.
    fn accept(&self, _request: &Request) -> Accept {
        Accept::No
    }

    /// Whether reading the rows of some keys costs less than reading them
    /// all, so that a link is better read by its keys than whole.
    fn seeks_keys(&self) -> bool {
        false
    }

    /// What a read does, in one line of the plan: the SQL, the file's path.
    /// The plan already says which source or link it is, before this, so it
    /// need not be repeated.
    fn describe(&self, request: &Request) -> String;

    /// Where the changes of its rows come from; None: they are read once.
    fn feed(&self) -> Option<Feed> {
        None
    }

    /// Whether its rows have an order they came in, and only come: what
    /// lateness can be judged by. A table's rows do not.
    fn arrives(&self) -> bool {
        self.feed().is_none_or(|feed| feed.grows)
    }

    /// The field that says when a row happened, and whether rows later than
    /// a lateness are set aside, so that a watermark passes.
    fn event_time(&self) -> Option<(&str, bool)> {
        None
    }

    /// What was set aside of its rows, where the source has facts that do.
    fn aside(&self) -> Option<Arc<Aside>> {
        None
    }

    /// The value itself where it is already in memory (`Source::value`).
    fn constant(&self) -> Option<&Value> {
        None
    }
}

/// One run of a query, given to every read in it.
#[derive(Clone, Debug, Default)]
pub struct Run(Arc<RunState>);

#[derive(Default)]
struct RunState {
    cancelled: AtomicBool,
    values: Mutex<HashMap<String, Arc<dyn Any + Send + Sync>>>,
}

impl fmt::Debug for RunState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RunState")
            .field("cancelled", &self.cancelled)
            .finish_non_exhaustive()
    }
}

impl Run {
    pub fn new() -> Run {
        Run::default()
    }

    /// Identifies the run, so that a reader can give all its reads one snapshot.
    pub fn id(&self) -> usize {
        Arc::as_ptr(&self.0) as usize
    }

    /// What the run keeps under `key`, made by `init` the first time: the
    /// snapshot that all reads of a database see. Dropped when the run ends,
    /// or when the last reader holding the `Arc` lets go of it. `init` may not
    /// call `state`.
    pub fn state<T: Any + Send + Sync>(
        &self,
        key: &str,
        init: impl FnOnce() -> Result<T>,
    ) -> Result<Arc<T>> {
        let mut values = self.0.values.lock().expect("the run's state");
        let value = match values.get(key) {
            Some(value) => value.clone(),
            None => {
                let value: Arc<dyn Any + Send + Sync> = Arc::new(init()?);
                values.insert(key.to_string(), value.clone());
                value
            }
        };
        value
            .downcast()
            .map_err(|_| PackageError::new(format!("run state '{key}' is of another type")))
    }

    /// The run is over: what it keeps is dropped. The session calls this once
    /// a query's rows are read, before a writer finishes.
    pub fn end(&self) {
        let values = std::mem::take(&mut *self.0.values.lock().expect("the run's state"));
        drop(values);
    }

    pub fn cancel(&self) {
        self.0.cancelled.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::Relaxed)
    }
}

/// Where a query's result goes. `begin`, any number of `write`s, `finish`; or
/// `abort` in place of what is left when the query fails.
pub trait Writer {
    /// `ty` is the result's type. An error says why it cannot be written, as a
    /// nested list to CSV, before anything is.
    fn begin(&mut self, ty: &NqlType) -> Result<()>;

    /// Some of the rows of a list, or once with the one value of any other type.
    fn write(&mut self, rows: Vec<Value>) -> Result<()>;

    /// The result is a list that is null, not an empty one: called once,
    /// instead of `write`. Gives whether what is written says so; a format
    /// with no null writes no rows, as of an empty list.
    fn null(&mut self) -> Result<bool> {
        Ok(false)
    }

    /// Called once the query's rows are all read and its run has ended, so a
    /// writer into the database that was read can change what was read here.
    fn finish(&mut self) -> Result<Written>;

    /// The query failed: leave nothing half-written.
    fn abort(&mut self) {}
}

/// What a writer wrote, for the user to read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Written {
    pub rows: u64,
    /// `out/report.parquet`; None for standard output.
    pub to: Option<String>,
}

/// The path an option gives, `~` expanded.
pub fn path_of(text: &str) -> PathBuf {
    match (text.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => PathBuf::from(home).join(rest),
        _ => PathBuf::from(text),
    }
}

struct Constant {
    value: Value,
    from: Option<String>,
}

impl Reader for Constant {
    fn read(&self, _keys: &[Key], _request: &Request, _run: &Run) -> Result<Batches> {
        Ok(Batches::of_value(self.value.clone()))
    }

    fn describe(&self, _request: &Request) -> String {
        match &self.from {
            Some(from) => from.clone(),
            None => "a value in memory".to_string(),
        }
    }

    fn constant(&self) -> Option<&Value> {
        Some(&self.value)
    }
}
