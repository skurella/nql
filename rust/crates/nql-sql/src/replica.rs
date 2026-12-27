//! A table kept equal to a value: what the writers of Postgres and SQLite
//! share.
//!
//! Where a row's id is made of its own columns, those are the primary key.
//! Elsewhere each row is found by the bytes of its id, held in the column
//! [`ID`], or for a long id by a hash of them, and a key that is given is only
//! a unique index. The table `nq_positions` holds
//! the positions the value is at and a number that each commit counts up, so
//! that two processes cannot keep one table.
//!
//! A cell with a nested value is changed from the value it has, which is held
//! here: a table with such columns starts over after a restart.

use nql::package::Cause;
use std::collections::BTreeMap;

use nql::change::{apply, Change, Entry, Held, Key};
use nql::package::prelude::*;
use nql::types::element::Kind;
use nql::types::ty::NqlType;
use sha2::{Digest, Sha256};

use crate::json::{json_text, json_value};
use crate::write::ResultShape;

/// The column that holds a row's id.
pub const ID: &str = "nq_id";
/// The table of positions.
pub const POSITIONS: &str = "nq_positions";

/// The longest id that is held as it is: an index entry has a limit (2704
/// bytes in Postgres), and a row's id may be all of the row.
const LONGEST_ID: usize = 1024;
/// What begins a hashed id. No key begins with it.
const HASHED: u8 = 0xFF;

/// What the column [`ID`] holds for the id `id`.
fn stored_id(id: &Key) -> Vec<u8> {
    let bytes = id.as_bytes();
    if bytes.len() <= LONGEST_ID {
        return bytes.to_vec();
    }
    let mut stored = vec![HASHED];
    stored.extend_from_slice(&Sha256::digest(bytes));
    stored
}

/// The values the key columns of a keyed table have in the row of id `id`.
pub fn key_values(id: &[u8]) -> Result<Vec<Value>> {
    let key = Key::from_bytes(id).ok_or_else(|| PackageError::new("an id that is no key"))?;
    let mut parts = key.decode();
    // A group's id is one struct of its key's values.
    if let [Value::Struct(values)] = parts.as_mut_slice() {
        return Ok(std::mem::take(values));
    }
    Ok(parts)
}

/// The columns of a kept table, and those of its key.
#[derive(Clone, Debug)]
pub struct KeptTable {
    pub columns: Vec<(String, NqlType)>,
    pub key: Vec<usize>,
    /// The key is what a row's id is made of, in the id's order: it is the
    /// primary key, and there is no column [`ID`].
    pub keyed: bool,
}

/// What there is where the table is to be.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    /// No table; `n` where `nq_positions` remembers one.
    Missing { n: Option<i64> },
    /// The table as this would make it, at the positions `at`.
    Ours { n: i64, at: Option<String> },
    /// A table that was not made so, and in what way.
    Other { why: String, n: Option<i64> },
}

/// A row: its id and the cells of all columns, or of those of an [`Update`].
#[derive(Clone, Debug)]
pub struct Row {
    pub id: Vec<u8>,
    pub cells: Vec<Value>,
}

impl Writes {
    /// The rows these write or take away, where the table is not cleared.
    pub fn rows(&self) -> u64 {
        let updated = self.update.iter().map(|u| u.rows.len()).sum::<usize>();
        (self.delete.len() + updated + self.insert.len()) as u64
    }
}

/// Rows of which the same columns change.
#[derive(Clone, Debug)]
pub struct Update {
    pub columns: Vec<usize>,
    pub rows: Vec<Row>,
}

/// What one commit does to the rows, in this order.
#[derive(Clone, Debug, Default)]
pub struct Writes {
    /// All rows go first.
    pub clear: bool,
    pub delete: Vec<Vec<u8>>,
    pub update: Vec<Update>,
    pub insert: Vec<Row>,
}

/// One commit of a kept table.
#[derive(Debug)]
pub struct Kept<'a> {
    pub table: &'a KeptTable,
    /// The number `nq_positions` must have; None: it must have no row.
    pub from: Option<i64>,
    /// The positions, as JSON.
    pub at: &'a str,
    /// Make the table anew, dropping one that is there.
    pub create: bool,
    pub writes: Writes,
}

impl Kept<'_> {
    /// All rows of a table that is there are written anew, so what changed is
    /// seen only by comparing it with what it held.
    pub fn rewrites(&self) -> bool {
        self.writes.clear && !self.create
    }
}

/// How many rows of `target` differ from the copy `old` taken before they were
/// written: those new or changed, and those gone, told by the columns `key`.
pub fn changed_rows(target: &str, old: &str, key: &[String]) -> String {
    let same: Vec<String> = key.iter().map(|c| format!("n.{c} = o.{c}")).collect();
    format!(
        "SELECT (SELECT count(*) FROM (SELECT * FROM {target} EXCEPT SELECT * FROM {old}) AS a) \
         + (SELECT count(*) FROM {old} AS o WHERE NOT EXISTS \
         (SELECT 1 FROM {target} AS n WHERE {}))",
        same.join(" AND ")
    )
}

/// A database that can hold a kept table.
pub trait Store: Send {
    fn look(&mut self, table: &KeptTable) -> Result<Found>;

    /// Moves `nq_positions` on and writes, all in one transaction; the rows
    /// that changed. Fails where the number is not `from`: another process
    /// keeps the table.
    fn commit(&mut self, kept: &Kept) -> Result<u64>;

    /// The table's own name.
    fn table(&self) -> &str;

    /// The table, for messages.
    fn name(&self) -> String;
}

/// What a commit fails with where another process has written.
pub fn fenced(table: &str) -> PackageError {
    PackageError::new(format!(
        "another process keeps the table {table}: its positions have moved on"
    ))
    .because(Cause::Refused)
}

/// The nested cells of rows by their ids, each by the column's place among the
/// nested ones.
type Nested = BTreeMap<Vec<u8>, Vec<Held>>;
/// What a commit changes of those; None: the row is gone.
type NestedChanges = Vec<(Vec<u8>, Option<Vec<Held>>)>;

/// A [`Replica`] that is a table of a database.
pub struct TableReplica<S> {
    store: S,
    key: Vec<String>,
    replace: bool,
    rebuild: bool,
    state: Option<State>,
}

struct State {
    table: KeptTable,
    list: bool,
    structs: bool,
    /// The places of the columns with nested values.
    nested: Vec<usize>,
    n: Option<i64>,
    create: bool,
    /// Whether the table holds the value, so that changes apply to it.
    whole: bool,
    held: Nested,
    written: u64,
}

impl<S: Store> TableReplica<S> {
    /// `key`: the columns of a unique index where the shape names none.
    /// `replace`: a table that is not as this would make it is dropped.
    pub fn new(store: S, key: Vec<String>, replace: bool) -> TableReplica<S> {
        TableReplica {
            store,
            key,
            replace,
            rebuild: false,
            state: None,
        }
    }

    fn commit(&mut self, at: &Positions, writes: Writes, held: NestedChanges) -> Result<()> {
        let state = self.state.as_mut().expect("begin was called");
        let dynamic = primitive(&PrimitiveType::new("dynamic"));
        let at = json_text(at, &dynamic).map_err(PackageError::new)?;
        let clear = writes.clear;
        let kept = Kept {
            table: &state.table,
            from: state.n,
            at: &at,
            create: state.create,
            writes,
        };
        let rows = self.store.commit(&kept)?;

        // What is held follows what is written.
        state.n = Some(state.n.map_or(1, |n| n + 1));
        state.create = false;
        state.whole = true;
        state.written += rows;
        if clear {
            state.held.clear();
        }
        for (id, cells) in held {
            match cells {
                Some(cells) => state.held.insert(id, cells),
                None => state.held.remove(&id),
            };
        }
        Ok(())
    }
}

/// The writes of one commit as they are gathered, with what is to be held.
#[derive(Default)]
struct Gathered {
    writes: Writes,
    updates: BTreeMap<Vec<usize>, Vec<Row>>,
    held: NestedChanges,
}

impl State {
    fn column_error(&self, column: usize, what: impl std::fmt::Display) -> PackageError {
        PackageError::new(format!("column '{}': {what}", self.table.columns[column].0))
    }

    fn cell(&self, column: usize, value: &Held) -> Result<Value> {
        match value.to_value() {
            Value::Error(message) => Err(self.column_error(column, message)),
            value => Ok(value),
        }
    }

    /// The value of each column in a row.
    fn columns<'a>(&self, row: &'a Held) -> Result<Vec<&'a Held>> {
        match row {
            Held::Value(Value::Error(message)) => Err(PackageError::new(message.to_string())),
            _ if !self.structs => Ok(vec![row]),
            Held::Struct(fields) => Ok(fields.iter().collect()),
            // A null struct is a row of nulls.
            _ => Ok(vec![row; self.table.columns.len()]),
        }
    }

    /// What the store finds a row of the id `id` by.
    fn found_by(&self, id: &Key) -> Vec<u8> {
        match self.table.keyed {
            true => id.as_bytes().to_vec(),
            false => stored_id(id),
        }
    }

    fn insert(&self, id: &[u8], row: &Held, out: &mut Gathered) -> Result<()> {
        let columns = self.columns(row)?;
        let cells = columns
            .iter()
            .enumerate()
            .map(|(i, value)| self.cell(i, value))
            .collect::<Result<_>>()?;
        out.writes.insert.push(Row {
            id: id.to_vec(),
            cells,
        });
        if !self.nested.is_empty() {
            let held = self.nested.iter().map(|&i| columns[i].clone()).collect();
            out.held.push((id.to_vec(), Some(held)));
        }
        Ok(())
    }

    /// The cells that a change of one row rewrites.
    fn update(&self, id: &[u8], change: &Change, out: &mut Gathered) -> Result<()> {
        let fields: Vec<(usize, Change)> = match change {
            Change::Set(row) => {
                let columns = self.columns(row)?.into_iter().enumerate();
                columns.map(|(i, v)| (i, Change::Set(v.clone()))).collect()
            }
            Change::Struct(fields) if self.structs => fields
                .iter()
                .map(|(i, c)| (*i as usize, c.clone()))
                .collect(),
            change if !self.structs => vec![(0, change.clone())],
            _ => return Err(PackageError::new("a change that is not one of a row")),
        };
        let mut held = None;
        let mut columns = Vec::with_capacity(fields.len());
        let mut cells = Vec::with_capacity(fields.len());
        for (column, change) in fields {
            let value = match self.nested.iter().position(|&i| i == column) {
                None => match change {
                    Change::Set(value) => value,
                    _ => return Err(self.column_error(column, "a change of part of a value")),
                },
                Some(place) => {
                    let held = match &mut held {
                        Some(held) => held,
                        None => {
                            let found = self.held.get(id).ok_or_else(missing)?;
                            held.insert(found.clone())
                        }
                    };
                    held[place] =
                        apply(&held[place], &change).map_err(|e| self.column_error(column, e))?;
                    held[place].clone()
                }
            };
            cells.push(self.cell(column, &value)?);
            columns.push(column);
        }
        if let Some(held) = held {
            out.held.push((id.to_vec(), Some(held)));
        }
        let row = Row {
            id: id.to_vec(),
            cells,
        };
        out.updates.entry(columns).or_default().push(row);
        Ok(())
    }

    /// All the rows of a value, in place of those there are.
    fn whole(&self, value: &Held, out: &mut Gathered) -> Result<()> {
        out.writes.clear = true;
        match value {
            Held::List(rows) if self.list => {
                for (id, _, row) in rows.iter() {
                    self.insert(&self.found_by(&id), row, out)?;
                }
                Ok(())
            }
            Held::Value(Value::Error(message)) => Err(PackageError::new(message.to_string())),
            // An absent list has no rows.
            _ if self.list => Ok(()),
            row => self.insert(Key::empty().as_bytes(), row, out),
        }
    }

    fn change(&self, change: &Change, out: &mut Gathered) -> Result<()> {
        if !self.list {
            return match change {
                Change::Set(value) => self.whole(value, out),
                change => self.update(Key::empty().as_bytes(), change, out),
            };
        }
        match change {
            Change::Set(value) => self.whole(value, out),
            Change::List(list) => {
                for (id, entry) in list.entries() {
                    let id = &self.found_by(id);
                    match entry {
                        Entry::Insert { value, .. } => self.insert(id, value, out)?,
                        Entry::Update {
                            change: Some(change),
                            ..
                        } => self.update(id, change, out)?,
                        // The rows of a table have no places.
                        Entry::Update { change: None, .. } => {}
                        Entry::Remove => {
                            out.writes.delete.push(id.to_vec());
                            out.held.push((id.to_vec(), None));
                        }
                    }
                }
                Ok(())
            }
            _ => Err(PackageError::new("a change that is not one of a list")),
        }
    }
}

fn missing() -> PackageError {
    PackageError::new("a change of a row that is not there").because(Cause::StartOver)
}

impl Gathered {
    fn finish(mut self) -> (Writes, NestedChanges) {
        let updates = self.updates.into_iter();
        self.writes.update = updates
            .map(|(columns, rows)| Update { columns, rows })
            .collect();
        (self.writes, self.held)
    }
}

/// Whether the columns at `key`, what an id is made of, can be the primary
/// key: each is a plain value that is always there, and a key that is `given`
/// names the same ones.
fn keys_rows(columns: &[(String, NqlType)], key: &[usize], given: &[usize]) -> bool {
    let plain = |&place: &usize| {
        let ty = &columns[place].1;
        let domain = ty.kind.as_primitive().map(|p| p.domain());
        let exact = matches!(
            domain,
            Some(
                Domain::Bool
                    | Domain::Integer { .. }
                    | Domain::Text { .. }
                    | Domain::Bytes { .. }
                    | Domain::Date
                    | Domain::Timestamp { .. }
            )
        );
        exact && !ty.optional
    };
    let mut sorted = (key.to_vec(), given.to_vec());
    sorted.0.sort_unstable();
    sorted.1.sort_unstable();
    let agrees = given.is_empty() || sorted.0 == sorted.1;
    !key.is_empty() && agrees && key.iter().all(plain)
}

/// The places of the columns with nested values, which are not read back.
fn nested(columns: &[(String, NqlType)]) -> Vec<usize> {
    let is_nested = |ty: &NqlType| {
        let dynamic = |p: &PrimitiveType| *p.domain() == Domain::Dynamic;
        ty.kind.as_primitive().is_none_or(dynamic)
    };
    let places = columns.iter().enumerate();
    let places = places.filter(|(_, (_, ty))| is_nested(ty));
    places.map(|(place, _)| place).collect()
}

impl<S: Store> Replica for TableReplica<S> {
    fn holds_positions(&self, shape: &Shape) -> bool {
        ResultShape::new(&shape.ty).is_ok_and(|result| nested(&result.columns).is_empty())
    }

    fn rebuild(&mut self) {
        self.rebuild = true;
    }

    fn begin(&mut self, shape: &Shape) -> Result<Option<Positions>> {
        if self.store.table().eq_ignore_ascii_case(POSITIONS) {
            return Err(PackageError::new(format!(
                "the table {POSITIONS} holds the positions of the kept tables: give another name"
            )));
        }
        let columns = ResultShape::new(&shape.ty)?.columns;
        if columns.iter().any(|c| c.0 == ID || c.0 == POSITIONS) {
            return Err(PackageError::new(format!(
                "the column '{ID}' is the table's own: give the field another name"
            )));
        }
        let (element, list) = match &shape.ty.kind {
            Kind::List(list) => (&*list.item, true),
            _ => (&shape.ty, false),
        };
        let places = |names: &[String]| -> Result<Vec<usize>> {
            let place = |name: &String| {
                let found = columns.iter().position(|c| c.0 == *name);
                found.ok_or_else(|| PackageError::new(format!("the key has no column '{name}'")))
            };
            names.iter().map(place).collect()
        };
        let given = places(&self.key)?;
        let carried = match (&shape.key, list) {
            (Some(names), true) => Some(places(names)?),
            _ => None,
        };
        let carried = carried.filter(|key| keys_rows(&columns, key, &given));
        let (key, keyed) = match carried {
            Some(key) => (key, true),
            None => (given, false),
        };
        let nested = nested(&columns);
        let table = KeptTable {
            columns,
            key,
            keyed,
        };
        let (n, create, at) = match self.store.look(&table)? {
            Found::Missing { n } => (n, true, None),
            Found::Ours { n, at } => (Some(n), false, at),
            Found::Other { n, .. } if self.replace => (n, true, None),
            // `nq_positions` has a row for a table nq made.
            Found::Other { n: Some(n), .. } if self.rebuild => (Some(n), true, None),
            Found::Other { why, .. } => {
                return Err(PackageError::new(format!(
                    "the table {} {why}: give the option `replace: true` to drop it and make it \
                     anew",
                    self.store.name()
                )))
            }
        };
        // Nested values are not read back, so such a table starts over.
        let at = at.filter(|_| nested.is_empty());
        let positions = at
            .map(|at| json_value(at.as_bytes()).map_err(PackageError::new))
            .transpose()?;
        self.state = Some(State {
            table,
            list,
            structs: matches!(element.kind, Kind::Struct(_)),
            nested,
            n,
            create,
            whole: positions.is_some(),
            held: Nested::new(),
            written: 0,
        });
        Ok(positions)
    }

    fn reset(&mut self, value: &Held, at: &Positions) -> Result<()> {
        let state = self.state.as_ref().expect("begin was called");
        let mut out = Gathered::default();
        state.whole(value, &mut out)?;
        let (writes, held) = out.finish();
        self.commit(at, writes, held)
    }

    fn apply(&mut self, change: Option<&Change>, at: &Positions) -> Result<()> {
        let state = self.state.as_ref().expect("begin was called");
        let mut out = Gathered::default();
        if !state.whole {
            return match change {
                // No positions are kept without a value to be at them.
                None => Ok(()),
                Some(_) => Err(PackageError::new("a change before the value")),
            };
        }
        if let Some(change) = change {
            state.change(change, &mut out)?;
        }
        let (writes, held) = out.finish();
        self.commit(at, writes, held)
    }

    fn finish(&mut self) -> Result<Written> {
        let rows = self.state.as_ref().map_or(0, |state| state.written);
        Ok(Written {
            rows,
            to: Some(self.store.name()),
        })
    }
}
