//! Tables in memory that change: rows with a primary key, several tables in one
//! log, to test what follows a source.

use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

use super::super::{
    Batches, Commit, Commits, Feed, Log, Names, PackageError, Reader, Request, Result, RowChange,
    Run, Source, TableChange, Wanted,
};
use crate::types::element::Kind;
use crate::types::ty::NqlType;
use crate::types::value::{Value, ValueKey};

/// How long a wait goes on before the run is asked whether it is cancelled.
const SLICE: Duration = Duration::from_millis(10);

/// A database of tables. A clone is the same database.
#[derive(Clone)]
pub struct Tables(Arc<Shared>);

struct Shared {
    /// Itself, for the commits a log opens to hold.
    this: Weak<Shared>,
    state: Mutex<State>,
    committed: Condvar,
}

#[derive(Default)]
struct State {
    tables: Vec<Table>,
    /// Every commit after `forgotten`, each the changes by table name.
    commits: Vec<Vec<(String, RowChange)>>,
    /// The commits dropped from the log.
    forgotten: usize,
    /// The last position a reader said it has stored.
    stored: Option<Value>,
    closed: bool,
}

struct Table {
    name: String,
    /// The places of the primary key's fields; none: the whole row names it.
    key: Vec<usize>,
    rows: Vec<Value>,
}

impl Table {
    fn names(&self, row: &Value) -> ValueKey {
        let Value::Struct(fields) = row else {
            panic!("{row:?} is not a row");
        };
        match self.key.is_empty() {
            true => ValueKey::exact(row),
            false => {
                let key = self.key.iter().map(|&at| fields[at].clone()).collect();
                ValueKey::exact(&Value::List(key))
            }
        }
    }

    fn find(&self, row: &Value) -> Option<usize> {
        let wanted = self.names(row);
        self.rows.iter().position(|r| self.names(r) == wanted)
    }

    /// Panics on a change of a row that is not there, or a second row of a key.
    fn apply(&mut self, change: &RowChange) {
        let missing = |row: &Value| panic!("{}: no row as {row:?}", self.name);
        let taken = |table: &Table, row: &Value| {
            let free = table.key.is_empty() || table.find(row).is_none();
            assert!(free, "{}: a second row as {row:?}", table.name);
        };
        match change {
            RowChange::Insert(row) => {
                taken(self, row);
                self.rows.push(row.clone());
            }
            RowChange::Update { before, after, .. } => {
                let old = before.as_ref().unwrap_or(after);
                let at = self.find(old).unwrap_or_else(|| missing(old));
                let row = self.rows.remove(at);
                if self.names(&row) != self.names(after) {
                    taken(self, after);
                }
                self.rows.insert(at, after.clone());
            }
            RowChange::Delete(row) => {
                let at = self.find(row).unwrap_or_else(|| missing(row));
                self.rows.remove(at);
            }
            RowChange::Put { before, after, .. } => {
                let old = before.as_ref().and_then(|row| self.find(row));
                if let Some(at) = old {
                    self.rows.remove(at);
                }
                match self.find(after) {
                    Some(at) => self.rows[at] = after.clone(),
                    None => self.rows.push(after.clone()),
                }
            }
            RowChange::Discard(row) => {
                if let Some(at) = self.find(row) {
                    self.rows.remove(at);
                }
            }
        }
    }
}

impl Default for Tables {
    fn default() -> Tables {
        Tables(Arc::new_cyclic(|this| Shared {
            this: this.clone(),
            state: Mutex::default(),
            committed: Condvar::default(),
        }))
    }
}

impl Tables {
    pub fn new() -> Tables {
        Tables::default()
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.state.lock().expect("the tables")
    }

    /// Makes a table of rows of `row`, a struct, keyed by the fields `key`
    /// (none: by the whole row), holding `rows`; gives it as a source.
    pub fn table(&self, name: &str, row: NqlType, key: &[&str], rows: Vec<Value>) -> Source {
        let Kind::Struct(record) = &row.kind else {
            panic!("a table's rows are structs");
        };
        let places = key
            .iter()
            .map(|field| record.field_index(field).expect("a field of the key"));
        let table = Table {
            name: name.to_string(),
            key: places.collect(),
            rows,
        };
        self.state().tables.push(table);
        let reader = TableReader {
            tables: self.clone(),
            name: name.to_string(),
            key: key.iter().map(|k| k.to_string()).collect(),
        };
        Source::new(super::super::list(row), reader)
    }

    /// Makes changes at once, each to the table named.
    pub fn commit(&self, changes: Vec<(&str, RowChange)>) {
        let mut state = self.state();
        for (name, change) in &changes {
            let table = state.tables.iter_mut().find(|t| t.name == *name);
            table.expect("a table of this name").apply(change);
        }
        let changes = changes.into_iter().map(|(n, c)| (n.to_string(), c));
        let commit = changes.collect();
        state.commits.push(commit);
        self.0.committed.notify_all();
    }

    /// No more commits will come.
    pub fn close(&self) {
        self.state().closed = true;
        self.0.committed.notify_all();
    }

    /// Drops the log up to now: it cannot be resumed from before.
    pub fn forget(&self) {
        let mut state = self.state();
        state.forgotten += state.commits.len();
        state.commits.clear();
    }

    /// The position of the last commit.
    pub fn position(&self) -> Value {
        let state = self.state();
        position(state.forgotten + state.commits.len())
    }

    /// The last position a reader said it has stored.
    pub fn stored(&self) -> Option<Value> {
        self.state().stored.clone()
    }

    /// The rows of the table `name` as they are.
    pub fn rows(&self, name: &str) -> Vec<Value> {
        let state = self.state();
        let table = state.tables.iter().find(|t| t.name == name);
        table.expect("a table of this name").rows.clone()
    }
}

fn position(commits: usize) -> Value {
    Value::Int(commits as i64)
}

struct TableReader {
    tables: Tables,
    name: String,
    key: Vec<String>,
}

impl Reader for TableReader {
    fn read(&self, _keys: &[super::super::Key], _request: &Request, _run: &Run) -> Result<Batches> {
        Ok(Batches::of_rows(self.tables.rows(&self.name)))
    }

    fn feed(&self) -> Option<Feed> {
        Some(Feed {
            log: self.tables.0.clone(),
            table: self.name.clone(),
            names: match self.key.is_empty() {
                true => Names::Whole,
                false => Names::Fields(self.key.clone()),
            },
            grows: false,
            appends: false,
        })
    }

    fn describe(&self, _request: &Request) -> String {
        format!("the table {}", self.name)
    }
}

/// One log of all the tables: a transaction over several is one commit.
impl Log for Shared {
    fn open(&self, tables: &[Wanted], from: Option<&Value>, run: &Run) -> Result<Box<dyn Commits>> {
        let state = self.state.lock().expect("the tables");
        for wanted in tables {
            if !state.tables.iter().any(|t| t.name == wanted.table) {
                return Err(PackageError::new(format!("no table '{}'", wanted.table)));
            }
        }
        let end = state.forgotten + state.commits.len();
        let (next, first) = match from {
            Some(Value::Int(at)) => {
                let at = usize::try_from(*at).ok();
                let at = at.filter(|at| (state.forgotten..=end).contains(at));
                let at = at.ok_or_else(|| {
                    PackageError::new("the log no longer goes back to that position")
                })?;
                (at, None)
            }
            Some(_) => return Err(PackageError::new("not a position of these tables")),
            // The rows as they are, of the tables wanted, in one commit.
            None => {
                let rows = tables.iter().enumerate().flat_map(|(index, wanted)| {
                    let table = state.tables.iter().find(|t| t.name == wanted.table);
                    let rows = table.expect("checked above").rows.iter().cloned();
                    let inserts = rows.map(RowChange::Insert).collect::<Vec<_>>();
                    (!inserts.is_empty()).then(|| (index, TableChange::Rows(inserts)))
                });
                (end, Some(rows.collect()))
            }
        };
        drop(state);
        Ok(Box::new(TableCommits {
            tables: Tables(self.this.upgrade().expect("the tables are there")),
            wanted: tables.iter().map(|w| w.table.clone()).collect(),
            next,
            first,
            run: run.clone(),
        }))
    }

    fn behind(&self, _tables: &[Wanted], from: &Value) -> Result<Option<String>> {
        let state = self.state.lock().expect("the tables");
        let Value::Int(at) = from else {
            return Ok(None);
        };
        let end = (state.forgotten + state.commits.len()) as i64;
        Ok(Some(format!("{} commits", end - at)))
    }

    fn describe(&self) -> String {
        "tables in memory".to_string()
    }
}

struct TableCommits {
    tables: Tables,
    wanted: Vec<String>,
    /// The commits taken.
    next: usize,
    /// The rows there were, until given.
    first: Option<Vec<(usize, TableChange)>>,
    run: Run,
}

impl Commits for TableCommits {
    fn next(&mut self, wait: Duration) -> Result<Commit> {
        let until = Instant::now() + wait;
        let mut state = self.tables.state();
        loop {
            if self.run.is_cancelled() {
                return Err(PackageError::cancelled());
            }
            let end = state.forgotten + state.commits.len();
            let (changes, waited) = if let Some(changes) = self.first.take() {
                (changes, false)
            } else if self.next < end {
                let at = self.next.checked_sub(state.forgotten);
                let at = at.ok_or_else(|| {
                    PackageError::new("the log no longer goes back to that position")
                })?;
                self.next += 1;
                let mut changes: Vec<(usize, Vec<RowChange>)> = Vec::new();
                for (name, change) in &state.commits[at] {
                    let Some(index) = self.wanted.iter().position(|w| w == name) else {
                        continue;
                    };
                    match changes.iter_mut().find(|(other, _)| *other == index) {
                        Some((_, rows)) => rows.push(change.clone()),
                        None => changes.push((index, vec![change.clone()])),
                    }
                }
                let changes = changes.into_iter();
                let changes = changes.map(|(i, rows)| (i, TableChange::Rows(rows)));
                (changes.collect(), false)
            } else {
                let left = until.saturating_duration_since(Instant::now());
                if !state.closed && !left.is_zero() {
                    let waited = self.tables.0.committed.wait_timeout(state, left.min(SLICE));
                    state = waited.expect("the tables").0;
                    continue;
                }
                (Vec::new(), true)
            };
            let caught_up = self.next == end;
            return Ok(Commit {
                changes,
                position: Some(position(self.next)),
                time: None,
                caught_up,
                ended: caught_up && state.closed && waited,
            });
        }
    }

    fn stored(&mut self, position: &Value) -> Result<()> {
        self.tables.state().stored = Some(position.clone());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::{field, primitive};
    use super::*;
    use crate::types::element::PrimitiveType;

    const NOW: Duration = Duration::ZERO;

    fn row(id: i64, name: &str) -> Value {
        Value::Struct(vec![Value::Int(id), Value::Text(name.into())])
    }

    fn row_type() -> NqlType {
        let id = field("id", primitive(&PrimitiveType::new("int")));
        let name = field("name", primitive(&PrimitiveType::new("text")));
        NqlType::structure(vec![id, name], false)
    }

    #[test]
    fn tables_share_a_log_and_resume() {
        let db = Tables::new();
        let a = db.table("a", row_type(), &["id"], vec![row(1, "x")]);
        let b = db.table("b", row_type(), &[], vec![]);
        let feeds = [a.reader.feed().unwrap(), b.reader.feed().unwrap()];
        assert!(Arc::ptr_eq(&feeds[0].log, &feeds[1].log));
        let wanted: Vec<Wanted> = feeds
            .iter()
            .map(|feed| Wanted {
                table: feed.table.clone(),
                fields: None,
            })
            .collect();

        let run = Run::new();
        let mut commits = feeds[0].log.open(&wanted, None, &run).unwrap();
        let first = commits.next(NOW).unwrap();
        let inserted = TableChange::Rows(vec![RowChange::Insert(row(1, "x"))]);
        assert_eq!(first.changes, [(0, inserted)]);
        assert_eq!(first.position, Some(Value::Int(0)));
        assert!(commits.next(NOW).unwrap().changes.is_empty());

        let changes = vec![
            (
                "a",
                RowChange::Update {
                    before: None,
                    after: row(1, "y"),
                    unchanged: Vec::new(),
                },
            ),
            ("b", RowChange::Insert(row(2, "z"))),
        ];
        db.commit(changes);
        db.commit(vec![("a", RowChange::Delete(row(1, "")))]);
        assert!(db.rows("a").is_empty());
        let second = commits.next(NOW).unwrap();
        assert_eq!(second.changes.len(), 2);
        assert!(!second.caught_up);
        commits.stored(&second.position.clone().unwrap()).unwrap();
        assert_eq!(db.stored(), Some(Value::Int(1)));

        // From a position, only what came after.
        let mut resumed = feeds[0].log.open(&wanted, Some(&Value::Int(1)), &run);
        let third = resumed.as_mut().ok().unwrap().next(NOW).unwrap();
        assert_eq!(third.position, Some(Value::Int(2)));
        db.close();
        assert!(commits.next(NOW).unwrap().position == Some(Value::Int(2)));
        assert!(commits.next(NOW).unwrap().ended);
        db.forget();
        let error = feeds[0].log.open(&wanted, Some(&Value::Int(1)), &run);
        assert!(error.err().unwrap().0.contains("no longer"));
    }
}
