//! Writing a result to a table of a file.

use std::path::PathBuf;

use nql::package::prelude::*;
use nql::types::decimal::Decimal;
use nql::types::domain::text_form;
use nql::types::element::Kind;
use nql::types::time::Timestamp;
use nql_sql::{json_text, quote, Mode, ResultShape};
use rusqlite::params_from_iter;
use rusqlite::types::Value as SqlValue;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WriteOptions {
    location: Option<String>,
    path: Option<String>,
    table: String,
    mode: Option<String>,
}

pub fn create(options: Options) -> Result<Box<dyn Writer>> {
    let options: WriteOptions = options.parse()?;
    let path = crate::file(options.location, options.path)?;
    let mode = Mode::parse(options.mode.as_deref())?;
    Ok(Box::new(SqliteWriter {
        path,
        table: options.table,
        mode,
        open: None,
    }))
}

struct SqliteWriter {
    path: PathBuf,
    table: String,
    mode: Mode,
    open: Option<Open>,
}

/// A write in its transaction.
struct Open {
    connection: rusqlite::Connection,
    shape: ResultShape,
    insert: String,
    /// The file was not there before.
    created: bool,
}

impl SqliteWriter {
    fn error(&self, error: impl std::fmt::Display) -> PackageError {
        PackageError(format!(
            "writing table '{}' of {}: {error}",
            self.table,
            self.path.display()
        ))
    }
}

/// The declared type of a column. Decimals and integers beyond 64 bits are
/// NUMERIC, and a value SQLite cannot hold exactly is refused.
fn declared(ty: &NqlType) -> String {
    let Kind::Primitive(p) = &ty.kind else {
        return "JSON".to_string();
    };
    let name = match p.domain() {
        Domain::Bool => "BOOLEAN",
        Domain::Integer { min, max } => {
            let narrow = *min >= i64::MIN.into() && *max <= i64::MAX.into();
            if narrow {
                "INTEGER"
            } else {
                "NUMERIC"
            }
        }
        Domain::Decimal {
            precision: Some(p),
            scale: Some(s),
        } => return format!("NUMERIC({p},{s})"),
        // `sqlite.numeric(p,s)`, whose domain is any decimal.
        Domain::Decimal { .. } if p.name().starts_with("numeric(") => {
            return p.name().to_ascii_uppercase()
        }
        Domain::Decimal { .. } => "NUMERIC",
        Domain::Float { .. } => "REAL",
        Domain::Bytes { .. } => "BLOB",
        Domain::Date => "DATE",
        Domain::Timestamp { .. } => "DATETIME",
        Domain::Dynamic => "JSON",
        Domain::Text { .. } | Domain::OneOf(_) | Domain::Opaque(_) | Domain::Type => "TEXT",
    };
    name.to_string()
}

fn cell(value: Value, ty: &NqlType) -> std::result::Result<SqlValue, String> {
    if value == Value::Null {
        return Ok(SqlValue::Null);
    }
    let domain = ty.kind.as_primitive().map(|p| p.domain());
    let domain = match domain {
        None | Some(Domain::Dynamic) => return json_text(&value, ty).map(SqlValue::Text),
        Some(domain) => domain,
    };
    Ok(match value {
        Value::Bool(b) => SqlValue::Integer(b.into()),
        Value::Int(n) => SqlValue::Integer(n),
        Value::Float(x) if x.is_nan() => return Err("SQLite cannot hold NaN".to_string()),
        Value::Float(x) => SqlValue::Real(x),
        Value::Decimal(d) => match d.to_i128().and_then(|n| i64::try_from(n).ok()) {
            Some(n) => SqlValue::Integer(n),
            None => {
                let x = d.to_f64();
                if Decimal::from_f64(x) != Some(d) {
                    return Err(format!("SQLite cannot hold {d} exactly"));
                }
                SqlValue::Real(x)
            }
        },
        Value::Text(text) => SqlValue::Text(text.to_string()),
        Value::Bytes(bytes) => SqlValue::Blob(bytes.to_vec()),
        // SQLite's date functions, and the reader, have four digits of a year.
        Value::Date(days) if !(0..=9999).contains(&Timestamp::from_date(days).year()) => {
            return Err("SQLite has dates of the years 0000 to 9999".to_string())
        }
        Value::Timestamp(t) if !(0..=9999).contains(&t.year()) => {
            return Err("SQLite has dates of the years 0000 to 9999".to_string())
        }
        value @ (Value::Date(_) | Value::Timestamp(_) | Value::Type(_)) => {
            SqlValue::Text(text_form(&value, domain))
        }
        other => return Err(format!("{other:?} is not a scalar")),
    })
}

impl Writer for SqliteWriter {
    fn begin(&mut self, ty: &NqlType) -> Result<()> {
        let shape = ResultShape::new(ty)?;
        let created = !self.path.exists();
        let connection = rusqlite::Connection::open(&self.path).map_err(|e| self.error(e))?;
        connection
            .busy_timeout(std::time::Duration::ZERO)
            .map_err(|e| self.error(e))?;
        let table = quote(&self.table);
        let columns: Vec<String> = shape
            .columns
            .iter()
            .map(|(name, ty)| {
                let dynamic = ty
                    .kind
                    .as_primitive()
                    .is_some_and(|p| *p.domain() == Domain::Dynamic);
                let null = if ty.optional || dynamic {
                    ""
                } else {
                    " NOT NULL"
                };
                format!("{} {}{null}", quote(name), declared(ty))
            })
            .collect();
        let columns = columns.join(", ");
        let setup = match self.mode {
            Mode::Create => format!("CREATE TABLE {table} ({columns})"),
            Mode::Append => format!("CREATE TABLE IF NOT EXISTS {table} ({columns})"),
            Mode::Replace => {
                format!("DROP TABLE IF EXISTS {table}; CREATE TABLE {table} ({columns})")
            }
        };
        let names: Vec<String> = shape.columns.iter().map(|c| quote(&c.0)).collect();
        let places = vec!["?"; names.len()].join(", ");
        let insert = format!(
            "INSERT INTO {table} ({}) VALUES ({places})",
            names.join(", ")
        );
        // Changes stay in memory until the commit, so that a query that reads
        // this file as it writes it is not locked out halfway.
        connection
            .execute_batch(&format!(
                "PRAGMA cache_spill = OFF; BEGIN IMMEDIATE; {setup}"
            ))
            .map_err(|e| self.error(e))?;
        self.open = Some(Open {
            connection,
            shape,
            insert,
            created,
        });
        Ok(())
    }

    fn write(&mut self, rows: Vec<Value>) -> Result<()> {
        let mut open = self.open.take().ok_or_else(|| self.error("not begun"))?;
        let result = insert(&mut open, rows);
        self.open = Some(open);
        result.map_err(|e| self.error(e))
    }

    fn finish(&mut self) -> Result<Written> {
        let open = self.open.take().ok_or_else(|| self.error("not begun"))?;
        open.connection
            .execute_batch("COMMIT")
            .map_err(|e| self.error(e))?;
        Ok(Written {
            rows: open.shape.written(),
            to: Some(self.path.display().to_string()),
        })
    }

    fn abort(&mut self) {
        let Some(open) = self.open.take() else {
            return;
        };
        let created = open.created;
        // Closing without a commit rolls back.
        drop(open);
        if created {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

fn insert(open: &mut Open, rows: Vec<Value>) -> std::result::Result<(), String> {
    let mut statement = open
        .connection
        .prepare_cached(&open.insert)
        .map_err(|e| e.to_string())?;
    for row in rows {
        let cells = open.shape.cells(row).map_err(|e| e.0)?;
        let cells = cells
            .into_iter()
            .zip(&open.shape.columns)
            .map(|(value, (name, ty))| cell(value, ty).map_err(|e| format!("column '{name}': {e}")))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        statement
            .execute(params_from_iter(cells))
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}
