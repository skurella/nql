//! Writing a result to a table, by `COPY`, in one transaction.

use std::io::Write as _;

use nql::package::prelude::*;
use nql::types::domain::text_form;
use nql::types::element::Kind;
use nql_sql::{json_text, quote, Mode, ResultShape};
use postgres::Client;
use serde::Deserialize;

use crate::message;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WriteOptions {
    location: Option<String>,
    url: Option<String>,
    schema: Option<String>,
    table: String,
    mode: Option<String>,
}

pub fn create(options: Options) -> Result<Box<dyn Writer>> {
    let options: WriteOptions = options.parse()?;
    Ok(Box::new(PostgresWriter {
        url: crate::url(options.location, options.url)?,
        schema: options.schema.unwrap_or_else(|| "public".to_string()),
        table: options.table,
        mode: Mode::parse(options.mode.as_deref())?,
        open: None,
    }))
}

/// The most bytes of a name in Postgres.
const NAME_BYTES: usize = 63;

struct PostgresWriter {
    url: String,
    schema: String,
    table: String,
    mode: Mode,
    open: Option<Open>,
}

struct Open {
    client: Client,
    shape: ResultShape,
    copy: String,
    /// What puts the new table in the old one's place.
    swap: Option<String>,
}

impl PostgresWriter {
    fn error(&self, error: impl std::fmt::Display) -> PackageError {
        PackageError::new(format!(
            "writing table '{}.{}': {error}",
            self.schema, self.table
        ))
    }
}

/// The type of a column.
pub(crate) fn declared(ty: &NqlType) -> String {
    let Kind::Primitive(p) = &ty.kind else {
        return "jsonb".to_string();
    };
    let name = match p.domain() {
        Domain::Bool => "boolean",
        Domain::Integer { min, max } => {
            let within = |low: i64, high: i64| *min >= low.into() && *max <= high.into();
            if within(i16::MIN.into(), i16::MAX.into()) {
                "smallint"
            } else if within(i32::MIN.into(), i32::MAX.into()) {
                "integer"
            } else if within(i64::MIN, i64::MAX) {
                "bigint"
            } else {
                "numeric"
            }
        }
        Domain::Decimal {
            precision: Some(p),
            scale: Some(s),
        } if s <= p => return format!("numeric({p},{s})"),
        Domain::Decimal { .. } => "numeric",
        Domain::Float { bits: 32 } => "real",
        Domain::Float { .. } => "double precision",
        Domain::Text {
            max_chars: Some(n @ 1..),
        } => return format!("varchar({n})"),
        Domain::Text { .. } | Domain::OneOf(_) | Domain::Type => "text",
        Domain::Bytes { .. } => "bytea",
        Domain::Date => "date",
        Domain::Timestamp { zoned: true, .. } => "timestamptz",
        Domain::Timestamp { .. } => "timestamp",
        // Postgres's own, back to what they were; others as text.
        Domain::Opaque(name) if p.package() == Some("postgres") => match &**name {
            own @ ("uuid" | "inet" | "cidr" | "macaddr" | "time" | "timetz" | "interval") => own,
            _ => "text",
        },
        Domain::Opaque(_) => "text",
        Domain::Dynamic => "jsonb",
    };
    name.to_string()
}

/// A cell's value as Postgres reads its text; None for null.
pub(crate) fn text(value: &Value, ty: &NqlType) -> std::result::Result<Option<String>, String> {
    if *value == Value::Null {
        return Ok(None);
    }
    let domain = ty.kind.as_primitive().map(|p| p.domain());
    Ok(Some(match (domain, value) {
        (None | Some(Domain::Dynamic), _) => json_text(value, ty)?,
        (_, Value::Float(x)) if x.is_nan() => "NaN".to_string(),
        (_, Value::Float(x)) if x.is_infinite() => {
            format!("{}Infinity", if *x < 0.0 { "-" } else { "" })
        }
        // Postgres keeps microseconds, and would round what is finer.
        (_, Value::Timestamp(t)) if t.nanos % 1_000 != 0 => {
            return Err("a time finer than a microsecond is not written to Postgres".to_string())
        }
        (Some(domain), Value::Date(_) | Value::Timestamp(_)) => {
            let text = text_form(value, domain);
            if text.starts_with(['-', '+']) || text.starts_with("0000") {
                return Err(format!("{text} is not written to Postgres"));
            }
            text
        }
        (_, Value::Bytes(bytes)) => {
            let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
            format!("\\x{hex}")
        }
        (Some(domain), Value::Bool(_) | Value::Int(_) | Value::Float(_) | Value::Decimal(_)) => {
            text_form(value, domain)
        }
        (Some(domain), Value::Text(_) | Value::Type(_)) => text_form(value, domain),
        (_, other) => return Err(format!("{other:?} is not a scalar")),
    }))
}

/// One cell of `COPY`'s text format.
fn cell(value: &Value, ty: &NqlType, line: &mut String) -> std::result::Result<(), String> {
    let Some(text) = text(value, ty)? else {
        line.push_str("\\N");
        return Ok(());
    };
    for c in text.chars() {
        match c {
            '\\' => line.push_str("\\\\"),
            '\t' => line.push_str("\\t"),
            '\n' => line.push_str("\\n"),
            '\r' => line.push_str("\\r"),
            c => line.push(c),
        }
    }
    Ok(())
}

/// The definition of a column of a result.
pub(crate) fn column(name: &str, ty: &NqlType) -> String {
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
}

fn copy(open: &mut Open, rows: Vec<Value>) -> std::result::Result<(), String> {
    let mut data = String::new();
    for row in rows {
        let cells = open.shape.cells(row).map_err(|e| e.0)?;
        for (i, (value, (name, ty))) in cells.iter().zip(&open.shape.columns).enumerate() {
            if i > 0 {
                data.push('\t');
            }
            cell(value, ty, &mut data).map_err(|e| format!("column '{name}': {e}"))?;
        }
        data.push('\n');
    }
    let mut writer = open.client.copy_in(open.copy.as_str()).map_err(message)?;
    writer
        .write_all(data.as_bytes())
        .map_err(|e| e.to_string())?;
    writer.finish().map_err(message)?;
    Ok(())
}

impl Writer for PostgresWriter {
    fn begin(&mut self, ty: &NqlType) -> Result<()> {
        let shape = ResultShape::new(ty)?;
        let columns = shape.columns.iter().map(|c| &c.0);
        let names = [&self.schema, &self.table].into_iter().chain(columns);
        if let Some(name) = names.into_iter().find(|name| name.len() > NAME_BYTES) {
            // Postgres cuts such a name without a word.
            return Err(self.error(format!(
                "the name '{name}' is longer than {NAME_BYTES} bytes"
            )));
        }
        let mut client = crate::connect(&self.url)?;
        let table = format!("{}.{}", quote(&self.schema), quote(&self.table));
        let columns: Vec<String> = shape
            .columns
            .iter()
            .map(|(name, ty)| column(name, ty))
            .collect();
        let columns = columns.join(", ");
        // A replacement is written under another name and takes the table's at
        // the end: dropping the table now would lock it against the query,
        // which may read it.
        let target = table;
        let (table, swap) = match self.mode {
            Mode::Replace => {
                let new = format!("nq_new_{}", std::process::id());
                let new = format!("{}.{}", quote(&self.schema), quote(&new));
                let rename = quote(&self.table);
                let swap =
                    format!("DROP TABLE IF EXISTS {target}; ALTER TABLE {new} RENAME TO {rename}");
                (new, Some(swap))
            }
            _ => (target, None),
        };
        let setup = match self.mode {
            Mode::Create | Mode::Replace => format!("CREATE TABLE {table} ({columns})"),
            Mode::Append => format!("CREATE TABLE IF NOT EXISTS {table} ({columns})"),
        };
        client
            .batch_execute(&format!("BEGIN; {setup}"))
            .map_err(|e| self.error(message(e)))?;
        let names: Vec<String> = shape.columns.iter().map(|c| quote(&c.0)).collect();
        let copy = format!("COPY {table} ({}) FROM STDIN", names.join(", "));
        self.open = Some(Open {
            client,
            shape,
            copy,
            swap,
        });
        Ok(())
    }

    fn write(&mut self, rows: Vec<Value>) -> Result<()> {
        let mut open = self.open.take().ok_or_else(|| self.error("not begun"))?;
        let result = copy(&mut open, rows);
        self.open = Some(open);
        result.map_err(|e| self.error(e))
    }

    fn finish(&mut self) -> Result<Written> {
        let mut open = self.open.take().ok_or_else(|| self.error("not begun"))?;
        let commit = match &open.swap {
            Some(swap) => format!("{swap}; COMMIT"),
            None => "COMMIT".to_string(),
        };
        open.client
            .batch_execute(&commit)
            .map_err(|e| self.error(message(e)))?;
        Ok(Written {
            rows: open.shape.written(),
            to: Some(format!("{}.{}", self.schema, self.table)),
        })
    }

    /// Closing the connection rolls the transaction back.
    fn abort(&mut self) {
        self.open = None;
    }
}
