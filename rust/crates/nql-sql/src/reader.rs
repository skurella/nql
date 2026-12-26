//! A database as a source, and the reader of one of its tables.

use std::sync::{Arc, Weak};

use nql::package::prelude::*;
use nql::package::BATCH_ROWS;

use crate::query::{compile, Dialect, Statement};
use crate::schema::{link_names, Schema, Table};

/// An open database.
pub trait Connection: Send + Sync {
    fn dialect(&self) -> Dialect;

    /// The rows of `statement`, each column decoded as
    /// `statement.columns[i]`. All fetches of one `run` see one snapshot where
    /// the database can give one. Stops when the run is cancelled.
    fn fetch(&self, statement: &Statement, run: &Run) -> Result<Vec<Vec<Value>>>;
}

/// The database as a struct named `name`, with a link for each table and view,
/// and on each table's record the links of its foreign keys.
///
/// The links work as long as the source does: they refer to the connection
/// without owning it, as records that link to each other would otherwise keep
/// it open for ever.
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
    let tables: Vec<Source> = schema
        .tables
        .iter()
        .zip(&records)
        .map(|(table, record)| {
            let reader = TableReader {
                table: table.clone(),
                connection: Arc::downgrade(&connection),
                dialect: connection.dialect(),
            };
            Source::new(list(record.ty()), reader)
        })
        .collect();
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
            records[from].relate(&link.name, ty, &tables[to], &on);
        } else {
            let ty = tables[from].ty.clone();
            let on: Vec<(&str, &str)> = referenced.zip(columns).collect();
            records[to].relate(&link.name, ty, &tables[from], &on);
        }
    }
    let root = record(name, Vec::new());
    for (table, source) in schema.tables.iter().zip(&tables) {
        root.relate(&table.name, source.ty.clone(), source, &[]);
    }
    Source::new(
        root.ty(),
        DatabaseReader {
            _connection: connection,
        },
    )
}

/// The database itself: one struct with no stored fields. It owns the
/// connection.
struct DatabaseReader {
    _connection: Arc<dyn Connection>,
}

impl Reader for DatabaseReader {
    fn read(&self, _keys: &[Key], _request: &Request, _run: &Run) -> Result<Batches> {
        Ok(Batches::of_value(Value::Struct(Vec::new())))
    }

    fn describe(&self, _request: &Request) -> String {
        "the database".to_string()
    }
}

struct TableReader {
    table: Table,
    connection: Weak<dyn Connection>,
    dialect: Dialect,
}

impl Reader for TableReader {
    fn read(&self, keys: &[Key], request: &Request, run: &Run) -> Result<Batches> {
        let doing = || format!("reading table '{}'", self.table.name);
        let connection = self
            .connection
            .upgrade()
            .ok_or_else(|| PackageError::new("the database is closed").while_(doing()))?;
        let query = compile(&self.table, request, self.dialect).ok_or_else(|| {
            PackageError::new("the request is not one the reader accepts").while_(doing())
        })?;
        let mut rows = Vec::new();
        for statement in query.statements(keys) {
            if run.is_cancelled() {
                return Err(PackageError::new("cancelled").while_(doing()));
            }
            let fetched = connection
                .fetch(&statement, run)
                .map_err(|e| e.while_(doing()))?;
            rows.extend(fetched.into_iter().map(|row| query.row(row)));
        }
        let keyed = !request.by.is_empty();
        let mut rows = rows.into_iter();
        Ok(Batches::new(std::iter::from_fn(move || {
            let batch: Vec<(usize, Value)> = rows.by_ref().take(BATCH_ROWS).collect();
            if batch.is_empty() {
                return None;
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

    fn describe(&self, request: &Request) -> String {
        match compile(&self.table, request, self.dialect) {
            Some(query) => query.describe(),
            None => format!("not accepted: {}", self.table.name),
        }
    }
}
