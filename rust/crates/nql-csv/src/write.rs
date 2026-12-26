use std::fs::File;
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use nql::package::prelude::*;
use nql::package::{Result, Written};
use nql::types::domain::{natural_domain, text_form};
use nql::types::element::Kind;
use nql::types::syntax::type_syntax;

use crate::{Layout, Place};

pub(crate) fn create(place: Place) -> Result<Box<dyn Writer>> {
    Ok(Box::new(CsvWriter {
        layout: place.layout()?,
        temporary: None,
        out: None,
        columns: Columns::Value(Domain::Dynamic),
        rows: 0,
    }))
}

enum Columns {
    /// A struct's fields.
    Fields(Vec<(String, Domain)>),
    /// Scalars, in one column named `value`.
    Value(Domain),
}

struct CsvWriter {
    layout: Layout,
    temporary: Option<PathBuf>,
    out: Option<csv::Writer<Box<dyn Write>>>,
    columns: Columns,
    rows: u64,
}

fn columns(ty: &NqlType) -> Result<Columns> {
    let row = match &ty.kind {
        Kind::List(list) => &*list.item,
        _ => ty,
    };
    let refuse = |what: String| Err(PackageError::new(format!("CSV cannot hold {what}")));
    match &row.kind {
        Kind::Primitive(p) => Ok(Columns::Value(p.domain().clone())),
        Kind::List(_) => refuse(format!("a nested list, {}", type_syntax(ty))),
        Kind::Struct(record) => {
            let mut columns = Vec::new();
            for field in &record.fields {
                let Some(p) = field.ty.kind.as_primitive() else {
                    return refuse(format!(
                        "field '{}', a {}",
                        field.name,
                        type_syntax(&field.ty)
                    ));
                };
                columns.push((field.name.clone(), p.domain().clone()));
            }
            Ok(Columns::Fields(columns))
        }
    }
}

/// A scalar as a field; null is empty.
fn cell(value: &Value, domain: &Domain, column: &str) -> Result<String> {
    let fail = |problem: &str| {
        Err(PackageError::new(format!(
            "cannot write {problem} in column '{column}' to CSV"
        )))
    };
    let natural;
    let domain = if *domain == Domain::Dynamic {
        natural = natural_domain(value);
        &natural
    } else {
        domain
    };
    match value {
        Value::Null => Ok(String::new()),
        Value::Error(message) => fail(&format!("an error value ({message})")),
        Value::Struct(_) | Value::Object(_) => fail("a struct"),
        Value::List(_) => fail("a list"),
        Value::Bytes(bytes) => match std::str::from_utf8(bytes) {
            Ok(text) => Ok(text.to_string()),
            Err(_) => fail("bytes that are not text"),
        },
        other => Ok(text_form(other, domain)),
    }
}

impl CsvWriter {
    fn failed(&self, error: impl std::fmt::Display) -> PackageError {
        let name = self
            .layout
            .file
            .as_ref()
            .map_or("standard output", |(_, name)| name);
        PackageError::new(format!("writing {name}: {error}"))
    }

    fn open(&mut self) -> io::Result<Box<dyn Write>> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let Some((path, _)) = &self.layout.file else {
            return Ok(Box::new(io::stdout()));
        };
        let mut name = path.file_name().unwrap_or_default().to_os_string();
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        name.push(format!(".{}-{number}.tmp", std::process::id()));
        let temporary = path.with_file_name(name);
        let file = File::create_new(&temporary)?;
        self.temporary = Some(temporary);
        Ok(Box::new(file))
    }

    fn record(&mut self, cells: &[String]) -> Result<()> {
        let out = self.out.as_mut().expect("begin was called");
        out.write_record(cells).map_err(|e| self.failed(e))
    }
}

impl Writer for CsvWriter {
    fn begin(&mut self, ty: &NqlType) -> Result<()> {
        // Refused before a file is made.
        self.columns = columns(ty)?;
        let out = self.open().map_err(|e| self.failed(e))?;
        let writer = csv::WriterBuilder::new()
            .delimiter(self.layout.delimiter)
            .from_writer(out);
        self.out = Some(writer);
        if self.layout.header {
            let names = match &self.columns {
                Columns::Value(_) => vec!["value".to_string()],
                Columns::Fields(fields) => fields.iter().map(|(name, _)| name.clone()).collect(),
            };
            self.record(&names)?;
        }
        Ok(())
    }

    fn write(&mut self, rows: Vec<Value>) -> Result<()> {
        for row in rows {
            let cells = match (&self.columns, &row) {
                (Columns::Value(domain), value) => vec![cell(value, domain, "value")?],
                (Columns::Fields(fields), Value::Struct(values)) => fields
                    .iter()
                    .zip(values)
                    .map(|((name, domain), value)| cell(value, domain, name))
                    .collect::<Result<_>>()?,
                // A null struct has no values.
                (Columns::Fields(fields), Value::Null) => vec![String::new(); fields.len()],
                (Columns::Fields(_), other) => {
                    return Err(PackageError::new(format!(
                        "cannot write {other:?} as a CSV row"
                    )))
                }
            };
            self.record(&cells)?;
            self.rows += 1;
        }
        let out = self.out.as_mut().expect("begin was called");
        out.flush().map_err(|e| self.failed(e))
    }

    fn finish(&mut self) -> Result<Written> {
        let mut out = self.out.take().expect("begin was called");
        out.flush().map_err(|e| self.failed(e))?;
        drop(out);
        let to = self.layout.file.as_ref().map(|(_, name)| name.clone());
        if let (Some(temporary), Some((path, _))) = (&self.temporary, &self.layout.file) {
            std::fs::rename(temporary, path).map_err(|e| self.failed(e))?;
            self.temporary = None;
        }
        Ok(Written {
            rows: self.rows,
            to,
        })
    }

    fn abort(&mut self) {
        self.out = None;
        if let Some(temporary) = self.temporary.take() {
            let _ = std::fs::remove_file(temporary);
        }
    }
}

impl Drop for CsvWriter {
    fn drop(&mut self) {
        self.abort();
    }
}
