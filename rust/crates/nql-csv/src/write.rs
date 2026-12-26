use std::fs::File;
use std::io::{self, Write};
use std::path::Path;

use flate2::write::GzEncoder;
use flate2::Compression;
use nql::package::prelude::*;
use nql::package::{Result, Written};
use nql::types::domain::{natural_domain, text_form};
use nql::types::element::Kind;
use nql_json::{to_json, Style};

use crate::{Layout, Place};

pub(crate) fn create(place: Place) -> Result<Box<dyn Writer>> {
    Ok(Box::new(CsvWriter {
        layout: place.layout()?,
        file: None,
        out: None,
        columns: Columns::Fields(Vec::new()),
        rows: 0,
    }))
}

enum Columns {
    /// A struct's fields.
    Fields(Vec<(String, NqlType)>),
    /// Anything else, in one column named `value`.
    Value(NqlType),
}

enum Out {
    Standard(io::Stdout),
    File(File),
    Gzip(Box<GzEncoder<File>>),
}

impl Write for Out {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        match self {
            Out::Standard(out) => out.write(bytes),
            Out::File(out) => out.write(bytes),
            Out::Gzip(out) => out.write(bytes),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Out::Standard(out) => out.flush(),
            Out::File(out) => out.flush(),
            // Flushing what gzip holds back would cost compression.
            Out::Gzip(_) => Ok(()),
        }
    }
}

struct CsvWriter {
    layout: Layout,
    /// The file being written, until it is whole.
    file: Option<AtomicFile>,
    out: Option<csv::Writer<Out>>,
    columns: Columns,
    rows: u64,
}

fn columns(ty: &NqlType) -> Columns {
    let row = match &ty.kind {
        Kind::List(list) => &*list.item,
        _ => ty,
    };
    match &row.kind {
        Kind::Struct(record) => Columns::Fields(
            record
                .fields
                .iter()
                .map(|field| (field.name.clone(), field.ty.clone()))
                .collect(),
        ),
        _ => Columns::Value(row.clone()),
    }
}

/// The message of the first error value in `value`.
fn error_in(value: &Value) -> Option<&str> {
    match value {
        Value::Error(message) => Some(message),
        Value::List(items) | Value::Struct(items) => items.iter().find_map(error_in),
        Value::Object(object) => object.iter().find_map(|(_, value)| error_in(value)),
        _ => None,
    }
}

/// A value as a field: null is empty, and a list or a struct is JSON.
fn cell(value: &Value, ty: &NqlType, column: &str) -> Result<String> {
    let fail = |problem: &str| {
        Err(PackageError::new(format!(
            "cannot write {problem} in column '{column}' to CSV"
        )))
    };
    if let Some(message) = error_in(value) {
        return fail(&format!("an error value ({message})"));
    }
    match value {
        Value::Null => Ok(String::new()),
        Value::Struct(_) | Value::Object(_) | Value::List(_) => {
            Ok(to_json(ty, value, Style::Compact))
        }
        Value::Bytes(bytes) => match std::str::from_utf8(bytes) {
            Ok(text) => Ok(text.to_string()),
            Err(_) => fail("bytes that are not text"),
        },
        other => {
            let domain = match ty.kind.as_primitive() {
                Some(p) if *p.domain() != Domain::Dynamic => p.domain().clone(),
                _ => natural_domain(other),
            };
            Ok(text_form(other, &domain))
        }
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

    fn open(&mut self) -> io::Result<Out> {
        let Some((path, _)) = &self.layout.file else {
            return Ok(Out::Standard(io::stdout()));
        };
        let (atomic, file) = AtomicFile::create(path)?;
        self.file = Some(atomic);
        let gzip = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("gz"));
        Ok(if gzip {
            Out::Gzip(Box::new(GzEncoder::new(file, Compression::default())))
        } else {
            Out::File(file)
        })
    }

    fn path(&self) -> Option<&Path> {
        self.layout.file.as_ref().map(|(path, _)| path.as_path())
    }

    fn record(&mut self, cells: &[String]) -> Result<()> {
        let out = self.out.as_mut().expect("begin was called");
        out.write_record(cells).map_err(|e| self.failed(e))
    }
}

impl Writer for CsvWriter {
    fn begin(&mut self, ty: &NqlType) -> Result<()> {
        self.columns = columns(ty);
        let out = self.open().map_err(|e| self.failed(e))?;
        let writer = csv::WriterBuilder::new()
            .delimiter(self.layout.delimiter(self.path()))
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
                (Columns::Value(ty), value) => vec![cell(value, ty, "value")?],
                (Columns::Fields(fields), Value::Struct(values)) => fields
                    .iter()
                    .zip(values)
                    .map(|((name, ty), value)| cell(value, ty, name))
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
        let out = self.out.take().expect("begin was called");
        let out = out.into_inner().map_err(|e| self.failed(e.error()))?;
        if let Out::Gzip(out) = out {
            out.finish().map_err(|e| self.failed(e))?;
        }
        let to = self.layout.file.as_ref().map(|(_, name)| name.clone());
        if let Some(file) = self.file.take() {
            file.commit().map_err(|e| self.failed(e))?;
        }
        Ok(Written {
            rows: self.rows,
            to,
        })
    }

    fn abort(&mut self) {
        self.out = None;
        self.file = None;
    }
}
