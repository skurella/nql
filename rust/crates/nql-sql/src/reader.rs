//! A database as a source, and the reader of one of its tables.

use std::sync::{Arc, Weak};

use nql::package::prelude::*;
use nql::package::BATCH_ROWS;

use crate::query::{compile, located, Dialect, Statement};
use crate::schema::{link_names, Schema, Table};

/// The rows of a statement as they arrive, some at a time.
pub type Rows = Box<dyn Iterator<Item = Result<Vec<Vec<Value>>>> + Send>;

/// An open database.
pub trait Connection: Send + Sync {
    fn dialect(&self) -> Dialect;

    /// The rows of `statement`, each column decoded as
    /// `statement.columns[i]`. All fetches of one `run` see one snapshot where
    /// the database can give one. Stops when the run is cancelled.
    fn fetch(&self, statement: &Statement, run: &Run) -> Result<Vec<Vec<Value>>>;

    /// Where the changes of `table`'s rows come from; None: they are read once.
    fn feed(&self, _table: &Table) -> Option<Feed> {
        None
    }

    /// The rows of `fetch` in chunks of at most `BATCH_ROWS`, where the
    /// database can give them without holding them all. Other statements are
    /// run while these are read.
    fn stream(&self, statement: Statement, run: &Run) -> Result<Rows> {
        let mut rows = self.fetch(&statement, run)?.into_iter();
        Ok(Box::new(std::iter::from_fn(move || {
            let chunk: Vec<Vec<Value>> = rows.by_ref().take(BATCH_ROWS).collect();
            (!chunk.is_empty()).then_some(Ok(chunk))
        })))
    }
}

/// The database as a struct named `name`, with a link for each table and view,
/// and on each table's record the links of its foreign keys.
///
/// The database's links own the connection. The links of foreign keys only
/// refer to it, as records that link to each other would otherwise keep it open
/// for ever: they work while the database's type or a table's reader is held.
pub fn database(name: &str, schema: Schema, connection: impl Connection + 'static) -> Source {
    let connection: Arc<dyn Connection> = Arc::new(connection);
    let records: Vec<Record> = schema
        .tables
        .iter()
        .map(|table| {
            let fields = table
                .columns
                .iter()
                .map(|c| field(&c.name, c.ty.clone()))
                .collect();
            record(&table.name, fields)
        })
        .collect();
    let source = |index: usize, held: Held| {
        let reader = TableReader {
            table: schema.tables[index].clone(),
            connection: held,
            dialect: connection.dialect(),
        };
        Source::new(list(records[index].ty()), reader)
    };
    for link in link_names(&schema) {
        let (from, index) = link.foreign_key;
        let key = &schema.tables[from].foreign_keys[index];
        let to = schema
            .tables
            .iter()
            .position(|t| t.name == key.table)
            .expect("a table of the schema");
        let columns = key.columns.iter().map(String::as_str);
        let referenced = key.referenced.iter().map(String::as_str);
        let weak = || Held::Referred(Arc::downgrade(&connection));
        if link.to_one {
            let nullable = key.columns.iter().any(|c| {
                let column = schema.tables[from].column(c).expect("a column");
                column.ty.optional
            });
            let mut ty = records[to].ty();
            if nullable {
                ty = optional(ty);
            }
            let on: Vec<(&str, &str)> = columns.zip(referenced).collect();
            records[from].relate(&link.name, ty, &source(to, weak()), &on);
        } else {
            let target = source(from, weak());
            let on: Vec<(&str, &str)> = referenced.zip(columns).collect();
            records[to].relate(&link.name, target.ty.clone(), &target, &on);
        }
    }
    let root = record(name, Vec::new());
    for (index, table) in schema.tables.iter().enumerate() {
        let target = source(index, Held::Owned(connection.clone()));
        root.relate(&table.name, target.ty.clone(), &target, &[]);
    }
    Source::new(root.ty(), DatabaseReader)
}

/// The database itself: one struct with no stored fields.
struct DatabaseReader;

impl Reader for DatabaseReader {
    fn read(&self, _keys: &[Key], _request: &Request, _run: &Run) -> Result<Batches> {
        Ok(Batches::of_value(Value::Struct(Vec::new())))
    }

    fn describe(&self, _request: &Request) -> String {
        "the database".to_string()
    }
}

enum Held {
    Owned(Arc<dyn Connection>),
    Referred(Weak<dyn Connection>),
}

struct TableReader {
    table: Table,
    connection: Held,
    dialect: Dialect,
}

impl Reader for TableReader {
    fn read(&self, keys: &[Key], request: &Request, run: &Run) -> Result<Batches> {
        let doing = format!("reading table '{}'", self.table.name);
        let connection = match &self.connection {
            Held::Owned(connection) => Some(connection.clone()),
            Held::Referred(connection) => connection.upgrade(),
        };
        let connection =
            connection.ok_or_else(|| PackageError::new("the database is closed").while_(&doing))?;
        let query = compile(&self.table, request, self.dialect).ok_or_else(|| {
            PackageError::new("the request is not one the reader accepts").while_(&doing)
        })?;
        if run.is_cancelled() {
            return Err(PackageError::cancelled());
        }
        // Rows of no key, as they are: as many as the table has.
        if request.by.is_empty() && request.aggregate.is_none() {
            let statement = query.statements(keys).remove(0);
            let rows = connection
                .stream(statement, run)
                .map_err(|e| e.while_(&doing))?;
            let shape = query.shape();
            return Ok(streamed(rows, shape, run.clone(), doing));
        }
        let mut rows = Vec::new();
        for statement in query.statements(keys) {
            if run.is_cancelled() {
                return Err(PackageError::cancelled());
            }
            let fetched = connection
                .fetch(&statement, run)
                .map_err(|e| e.while_(&doing))?;
            rows.extend(fetched.into_iter().map(|row| query.row(row)));
        }
        let keyed = !request.by.is_empty();
        let mut rows = rows.into_iter();
        let run = run.clone();
        let mut ended = false;
        Ok(Batches::new(std::iter::from_fn(move || {
            let batch: Vec<(usize, Value)> = rows.by_ref().take(BATCH_ROWS).collect();
            if ended || batch.is_empty() {
                return None;
            }
            if run.is_cancelled() {
                ended = true;
                return Some(Err(PackageError::cancelled()));
            }
            Some(Ok(if keyed {
                Batch::keyed(batch)
            } else {
                Batch::of_rows(batch.into_iter().map(|(_, row)| row).collect())
            }))
        })))
    }

    fn accept(&self, request: &Request) -> Accept {
        compile(&self.table, request, self.dialect).map_or(Accept::No, |query| query.accept())
    }

    fn arrives(&self) -> bool {
        false
    }

    fn seeks_keys(&self) -> bool {
        true
    }

    fn feed(&self) -> Option<Feed> {
        let connection = match &self.connection {
            Held::Owned(connection) => connection.clone(),
            Held::Referred(connection) => connection.upgrade()?,
        };
        connection.feed(&self.table)
    }

    fn describe(&self, request: &Request) -> String {
        match compile(&self.table, request, self.dialect) {
            Some(query) => query.describe(),
            None => format!("not accepted: {}", self.table.name),
        }
    }
}

/// The batches of rows that arrive: each row the struct of `shape`, which names
/// the fields that were selected. Ends after an error.
fn streamed(rows: Rows, shape: Vec<Option<String>>, run: Run, doing: String) -> Batches {
    // Dropped at the end, which lets go of the database's locks.
    let mut rows = Some(rows);
    Batches::new(std::iter::from_fn(move || {
        let chunk = match &mut rows {
            None => return None,
            Some(_) if run.is_cancelled() => Err(PackageError::cancelled()),
            Some(rows) => match rows.next() {
                Some(Err(error)) if error != PackageError::cancelled() => Err(error.while_(&doing)),
                Some(chunk) => chunk,
                None => Ok(Vec::new()),
            },
        };
        if !matches!(&chunk, Ok(chunk) if !chunk.is_empty()) {
            rows = None;
        }
        if matches!(&chunk, Ok(chunk) if chunk.is_empty()) {
            return None;
        }
        Some(chunk.map(|chunk| {
            let structs = chunk.into_iter().map(|row| {
                let mut values = row.into_iter();
                let fields = shape.iter().map(|selected| match selected {
                    Some(place) => located(values.next().expect("a column"), &|| place.clone()),
                    None => Value::Null,
                });
                Value::Struct(fields.collect())
            });
            Batch::of_rows(structs.collect())
        }))
    }))
}
