//! Keeping a table of a file equal to a value.

use nql::package::Cause;
use rusqlite::ErrorCode;
use std::any::Any;
use std::path::PathBuf;
use std::time::Duration;

use nql::package::prelude::*;
use nql_sql::{
    changed_rows, fenced, key_values, quote, Found, Kept, KeptTable, Row, Store, TableReplica,
    Update, ID, POSITIONS,
};
use rusqlite::types::Value as SqlValue;
use rusqlite::{params_from_iter, Connection, OptionalExtension, TransactionBehavior};
use serde::Deserialize;

use crate::write::{cell, column};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KeepOptions {
    location: Option<String>,
    path: Option<String>,
    table: String,
    #[serde(default, deserialize_with = "nql::package::one_or_many")]
    key: Vec<String>,
    #[serde(default)]
    replace: bool,
}

pub fn keep(options: Options) -> Result<Box<dyn Replica>> {
    let options: KeepOptions = options.parse()?;
    let store = SqliteStore {
        path: crate::file(options.location, options.path)?,
        table: options.table,
        connection: None,
    };
    Ok(Box::new(TableReplica::new(
        store,
        options.key,
        options.replace,
    )))
}

struct SqliteStore {
    path: PathBuf,
    table: String,
    connection: Option<Connection>,
}

/// The unique index of a table's key.
fn index_of(table: &str) -> String {
    format!("nq_key_{table}")
}

/// The names, declared types, nullability and places in the primary key of a
/// table's columns.
type Columns = Vec<(String, String, bool, i64)>;

fn definition(table: &KeptTable) -> String {
    let columns: Vec<String> = table.columns.iter().map(|(n, t)| column(n, t)).collect();
    let columns = columns.join(", ");
    match table.keyed {
        true => format!("{columns}, PRIMARY KEY ({})", key_names(table).join(", ")),
        false => format!("{columns}, {} BLOB PRIMARY KEY NOT NULL", quote(ID)),
    }
}

fn key_names(table: &KeptTable) -> Vec<String> {
    let names = table.key.iter();
    names.map(|&i| quote(&table.columns[i].0)).collect()
}

fn columns_of(connection: &Connection, table: &str) -> rusqlite::Result<Columns> {
    let mut statement = connection
        .prepare("SELECT name, type, \"notnull\", pk FROM pragma_table_info(?1) ORDER BY cid")?;
    let rows = statement.query_map([table], |r| {
        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
    })?;
    rows.collect()
}

/// Whether a table of this name is there.
fn exists(connection: &Connection, table: &str) -> rusqlite::Result<bool> {
    connection.query_row(
        "SELECT count(*) > 0 FROM sqlite_schema WHERE name = ?1 COLLATE NOCASE",
        [table],
        |r| r.get(0),
    )
}

/// Why a write did not go through.
enum Failure {
    /// Refused, and of what.
    Refused(String, Cause),
    Sql(rusqlite::Error),
    Other(String),
}

impl From<rusqlite::Error> for Failure {
    fn from(error: rusqlite::Error) -> Failure {
        Failure::Sql(error)
    }
}

fn missing() -> Failure {
    let missing = "a change of a row that is not there".to_string();
    Failure::Refused(missing, Cause::StartOver)
}

/// The values SQLite holds for the cells of `columns`.
fn values(
    table: &KeptTable,
    columns: &[usize],
    row: &Row,
) -> std::result::Result<Vec<SqlValue>, Failure> {
    let cells = columns.iter().zip(&row.cells);
    cells
        .map(|(&i, value)| {
            let (name, ty) = &table.columns[i];
            cell(value.clone(), ty).map_err(|e| Failure::Other(format!("column '{name}': {e}")))
        })
        .collect()
}

/// The columns that tell a row.
fn found_by(table: &KeptTable) -> Vec<String> {
    match table.keyed {
        true => key_names(table),
        false => vec![quote(ID)],
    }
}

/// The condition that finds one row, and what it takes for the row of `id`.
fn condition(table: &KeptTable) -> String {
    let equal: Vec<String> = found_by(table)
        .iter()
        .map(|name| format!("{name} = ?"))
        .collect();
    equal.join(" AND ")
}

fn finding(table: &KeptTable, id: &[u8]) -> std::result::Result<Vec<SqlValue>, Failure> {
    if !table.keyed {
        return Ok(vec![SqlValue::Blob(id.to_vec())]);
    }
    let cells = key_values(id).map_err(|e| Failure::Other(e.0.into()))?;
    let row = Row {
        id: Vec::new(),
        cells,
    };
    values(table, &table.key, &row)
}

/// `(a, b) = (1, 'x')`, of the key of a row of all columns.
fn key_of(table: &KeptTable, row: &[SqlValue]) -> String {
    let names: Vec<&str> = table
        .key
        .iter()
        .map(|&i| table.columns[i].0.as_str())
        .collect();
    let values: Vec<String> = table
        .key
        .iter()
        .map(|&i| match &row[i] {
            SqlValue::Null => "null".to_string(),
            SqlValue::Integer(n) => n.to_string(),
            SqlValue::Real(x) => x.to_string(),
            SqlValue::Text(text) => format!("{text:?}"),
            SqlValue::Blob(bytes) => format!("{} bytes", bytes.len()),
        })
        .collect();
    format!("({}) = ({})", names.join(", "), values.join(", "))
}

/// Inserts rows of the values of all columns, and their ids where the table
/// holds them.
fn insert(
    connection: &Connection,
    target: &str,
    table: &KeptTable,
    rows: Vec<(Vec<u8>, Vec<SqlValue>)>,
) -> std::result::Result<(), Failure> {
    let mut names: Vec<String> = table.columns.iter().map(|c| quote(&c.0)).collect();
    if !table.keyed {
        names.push(quote(ID));
    }
    let places = vec!["?"; names.len()].join(", ");
    let mut statement = connection.prepare(&format!(
        "INSERT INTO {target} ({}) VALUES ({places})",
        names.join(", ")
    ))?;
    for (id, row) in rows {
        let mut parameters = row;
        if !table.keyed {
            parameters.push(SqlValue::Blob(id));
        }
        statement
            .execute(params_from_iter(&parameters))
            .map_err(|error| {
                let unique = error.to_string().starts_with("UNIQUE constraint failed");
                match unique && !table.key.is_empty() {
                    true => Failure::Other(format!(
                        "two rows have one key: {}",
                        key_of(table, &parameters)
                    )),
                    false => Failure::Sql(error),
                }
            })?;
    }
    Ok(())
}

fn write(connection: &Connection, target: &str, kept: &Kept) -> std::result::Result<(), Failure> {
    let (table, writes) = (kept.table, &kept.writes);
    let found = condition(table);
    if writes.clear && !kept.create {
        connection.execute_batch(&format!("DELETE FROM {target}"))?;
    }
    let mut delete = connection.prepare(&format!("DELETE FROM {target} WHERE {found}"))?;
    for id in &writes.delete {
        if delete.execute(params_from_iter(finding(table, id)?))? != 1 {
            return Err(missing());
        }
    }

    // Rows whose key changes are taken out first and put in again, as the
    // unique index is checked at each statement. A primary key that names
    // rows does not change.
    let names: Vec<String> = table.columns.iter().map(|c| quote(&c.0)).collect();
    let take = format!(
        "DELETE FROM {target} WHERE {found} RETURNING {}",
        names.join(", ")
    );
    let mut again = Vec::new();
    let mut rest = Vec::new();
    for update in &writes.update {
        let rekeyed = update.columns.iter().any(|i| table.key.contains(i));
        if table.keyed || !rekeyed {
            rest.push(update);
            continue;
        }
        let mut take = connection.prepare(&take)?;
        for row in &update.rows {
            let found = take
                .query_row(params_from_iter(finding(table, &row.id)?), |r| {
                    (0..names.len()).map(|i| r.get::<_, SqlValue>(i)).collect()
                })
                .optional()?;
            let mut held: Vec<SqlValue> = found.ok_or_else(missing)?;
            for (&i, value) in update
                .columns
                .iter()
                .zip(values(table, &update.columns, row)?)
            {
                held[i] = value;
            }
            again.push((row.id.clone(), held));
        }
    }
    for Update { columns, rows } in rest {
        let set: Vec<String> = columns
            .iter()
            .map(|&i| format!("{} = ?", quote(&table.columns[i].0)))
            .collect();
        let sql = format!("UPDATE {target} SET {} WHERE {found}", set.join(", "));
        let mut statement = connection.prepare(&sql)?;
        for row in rows {
            let mut parameters = values(table, columns, row)?;
            parameters.extend(finding(table, &row.id)?);
            if statement.execute(params_from_iter(parameters))? != 1 {
                return Err(missing());
            }
        }
    }
    let all: Vec<usize> = (0..table.columns.len()).collect();
    for row in &writes.insert {
        again.push((row.id.clone(), values(table, &all, row)?));
    }
    insert(connection, target, table, again)
}

impl SqliteStore {
    fn error(&self, error: impl std::fmt::Display + 'static) -> PackageError {
        let code = (&error as &dyn Any).downcast_ref::<rusqlite::Error>();
        let code = code.and_then(rusqlite::Error::sqlite_error_code);
        let failed = { PackageError::new(format!("keeping table {}: {error}", self.name())) };
        match code {
            Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => {
                failed.because(Cause::Busy)
            }
            _ => failed,
        }
    }

    fn connection(&mut self) -> Result<Connection> {
        if let Some(connection) = self.connection.take() {
            return Ok(connection);
        }
        let connection = Connection::open(&self.path).map_err(|e| self.error(e))?;
        connection
            .busy_timeout(Duration::from_secs(10))
            .map_err(|e| self.error(e))?;
        Ok(connection)
    }

    fn found(&self, connection: &Connection, table: &KeptTable) -> rusqlite::Result<Found> {
        let mut row = None;
        if exists(connection, POSITIONS)? {
            let select = format!("SELECT n, at FROM {POSITIONS} WHERE name = ?1");
            row = connection
                .query_row(&select, [&self.table], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?;
        }
        let n: Option<i64> = row.as_ref().map(|r: &(i64, Option<String>)| r.0);
        if !exists(connection, &self.table)? {
            return Ok(Found::Missing { n });
        }
        let Some((counted, at)) = row else {
            let why = "was not made by nq".to_string();
            return Ok(Found::Other { why, n });
        };
        // A table in memory says what the columns would be.
        let scratch = Connection::open_in_memory()?;
        scratch.execute_batch(&format!("CREATE TABLE nq_shape ({})", definition(table)))?;
        let held = columns_of(connection, &self.table)?;
        if held != columns_of(&scratch, "nq_shape")? {
            let names: Vec<String> = held
                .into_iter()
                .map(|c| format!("{} {}", c.0, c.1))
                .collect();
            let why = format!("has other columns: {}", names.join(", "));
            return Ok(Found::Other { why, n });
        }
        let held: Vec<String> = connection
            .prepare("SELECT name FROM pragma_index_info(?1) ORDER BY seqno")?
            .query_map([index_of(&self.table)], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        // A keyed table has no other index.
        let indexed = table.key.iter().filter(|_| !table.keyed);
        let key: Vec<&str> = indexed.map(|&i| table.columns[i].0.as_str()).collect();
        if held != key {
            let why = match held.is_empty() {
                true => "was made without a key".to_string(),
                false => format!("has another key: ({})", held.join(", ")),
            };
            return Ok(Found::Other { why, n });
        }
        Ok(Found::Ours { n: counted, at })
    }

    fn transact(
        &self,
        connection: &mut Connection,
        kept: &Kept,
    ) -> std::result::Result<u64, Failure> {
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute_batch(&format!(
            "CREATE TABLE IF NOT EXISTS {POSITIONS} \
             (name TEXT PRIMARY KEY, n INTEGER NOT NULL, at TEXT)"
        ))?;
        let marked = match kept.from {
            None => transaction.execute(
                &format!(
                    "INSERT INTO {POSITIONS} (name, n, at) VALUES (?1, 1, ?2) \
                     ON CONFLICT DO NOTHING"
                ),
                (&self.table, kept.at),
            )?,
            Some(n) => transaction.execute(
                &format!("UPDATE {POSITIONS} SET n = n + 1, at = ?2 WHERE name = ?1 AND n = ?3"),
                (&self.table, kept.at, n),
            )?,
        };
        if marked != 1 {
            return Err(Failure::Refused(
                fenced(&self.name()).0.into(),
                Cause::Refused,
            ));
        }
        let target = quote(&self.table);
        if kept.create {
            transaction.execute_batch(&format!(
                "DROP TABLE IF EXISTS {target}; CREATE TABLE {target} ({}) WITHOUT ROWID",
                definition(kept.table)
            ))?;
            let key = &kept.table.key;
            if !kept.table.keyed && !key.is_empty() {
                let columns: Vec<String> = key
                    .iter()
                    .map(|&i| quote(&kept.table.columns[i].0))
                    .collect();
                transaction.execute_batch(&format!(
                    "CREATE UNIQUE INDEX {} ON {target} ({})",
                    quote(&index_of(&self.table)),
                    columns.join(", ")
                ))?;
            }
        }
        if kept.rewrites() {
            transaction.execute_batch(&format!(
                "CREATE TEMPORARY TABLE nq_old AS SELECT * FROM {target}"
            ))?;
        }
        write(&transaction, &target, kept)?;
        let changed = match kept.rewrites() {
            true => {
                let count = changed_rows(&target, "temp.nq_old", &found_by(kept.table));
                let changed = transaction.query_row(&count, [], |r| r.get::<_, i64>(0))?;
                transaction.execute_batch("DROP TABLE temp.nq_old")?;
                changed.unsigned_abs()
            }
            false => kept.writes.rows(),
        };
        transaction.commit()?;
        Ok(changed)
    }
}

impl Store for SqliteStore {
    fn look(&mut self, table: &KeptTable) -> Result<Found> {
        // Looking makes no file.
        if !self.path.exists() {
            return Ok(Found::Missing { n: None });
        }
        let connection = self.connection()?;
        let found = self.found(&connection, table).map_err(|e| self.error(e));
        self.connection = Some(connection);
        found
    }

    /// A transaction that is dropped rolls back.
    fn commit(&mut self, kept: &Kept) -> Result<u64> {
        let mut connection = self.connection()?;
        let result = self.transact(&mut connection, kept);
        self.connection = Some(connection);
        result.map_err(|failure| match failure {
            Failure::Sql(error) => self.error(error),
            Failure::Other(message) => self.error(message),
            Failure::Refused(message, cause) => self.error(message).because(cause),
        })
    }

    fn table(&self) -> &str {
        &self.table
    }

    fn name(&self) -> String {
        format!("{} of {}", self.table, self.path.display())
    }
}
