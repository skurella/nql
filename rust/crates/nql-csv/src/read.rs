use std::fs::File;
use std::io::{BufReader, Cursor, Read};
use std::path::PathBuf;
use std::sync::Arc;

use nql::package::prelude::*;
use nql::package::Result;
use nql::types::decimal::Decimal;
use nql::types::domain::convert;
use serde::Deserialize;

use crate::{Layout, Place};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReadOptions {
    location: Option<String>,
    path: Option<String>,
    header: Option<bool>,
    delimiter: Option<String>,
    types: Option<Types>,
}

#[derive(Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Types {
    Infer,
    Text,
}

/// A file, or standard input, which is kept to be read again.
#[derive(Clone)]
enum Data {
    File(PathBuf),
    Memory(Arc<[u8]>),
}

#[derive(Clone)]
struct Input {
    name: Arc<str>,
    data: Data,
    header: bool,
    delimiter: u8,
}

type Records = csv::Reader<Box<dyn Read + Send>>;

impl Input {
    fn records(&self) -> Result<Records> {
        let mut input: Box<dyn Read + Send> = match &self.data {
            Data::File(path) => Box::new(BufReader::new(
                File::open(path).map_err(|e| PackageError::new(format!("{}: {e}", self.name)))?,
            )),
            Data::Memory(bytes) => Box::new(Cursor::new(bytes.clone())),
        };
        // A byte order mark is not part of the first name.
        let mut start = Vec::new();
        input
            .by_ref()
            .take(3)
            .read_to_end(&mut start)
            .map_err(|e| PackageError::new(format!("{}: {e}", self.name)))?;
        if start == b"\xef\xbb\xbf" {
            start.clear();
        }
        Ok(csv::ReaderBuilder::new()
            .has_headers(self.header)
            .delimiter(self.delimiter)
            .from_reader(Box::new(Cursor::new(start).chain(input))))
    }

    fn error(&self, error: csv::Error) -> PackageError {
        let line = error
            .position()
            .map_or(String::new(), |p| format!(":{}", p.line()));
        let message = match error.kind() {
            csv::ErrorKind::UnequalLengths {
                expected_len, len, ..
            } => format!("{len} fields where {expected_len} are expected"),
            csv::ErrorKind::Utf8 { .. } => "is not UTF-8".to_string(),
            _ => error.to_string(),
        };
        PackageError::new(format!("{}{line}: {message}", self.name))
    }
}

/// What the values of one column are.
#[derive(Clone, Copy, Default)]
struct Column {
    kind: Option<Seen>,
    empty: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Seen {
    Bool,
    Int,
    Decimal,
    Float,
    Text,
}

impl Column {
    fn add(&mut self, text: &str) {
        if text.is_empty() {
            self.empty = true;
            return;
        }
        use Seen::*;
        let seen = kind_of(text);
        self.kind = Some(match (self.kind.unwrap_or(seen), seen) {
            (a, b) if a == b => a,
            (Int, Decimal) | (Decimal, Int) => Decimal,
            (Int | Decimal, Float) | (Float, Int | Decimal) => Float,
            _ => Text,
        });
    }

    fn ty(&self) -> NqlType {
        let name = match self.kind {
            Some(Seen::Bool) => "bool",
            Some(Seen::Int) => "int",
            Some(Seen::Decimal) => "decimal",
            Some(Seen::Float) => "float",
            Some(Seen::Text) | None => "text",
        };
        let ty = primitive(&PrimitiveType::new(name));
        if self.empty {
            optional(ty)
        } else {
            ty
        }
    }
}

fn kind_of(text: &str) -> Seen {
    if text == "true" || text == "false" {
        return Seen::Bool;
    }
    if !is_number(text) {
        return Seen::Text;
    }
    // With an exponent, a float; one too large for it is kept as written.
    let float = || match text.parse::<f64>() {
        Ok(x) if x.is_finite() => Seen::Float,
        _ => Seen::Text,
    };
    if text.contains(['e', 'E']) {
        return float();
    }
    match text.parse::<Decimal>() {
        // Only a float has a negative zero.
        Ok(d) if d.is_zero() && text.starts_with('-') && text.contains('.') => Seen::Float,
        Ok(_) if text.contains('.') => Seen::Decimal,
        Ok(_) if text.parse::<i64>().is_ok() => Seen::Int,
        Ok(_) => Seen::Decimal,
        // More digits than a decimal holds.
        Err(_) => Seen::Text,
    }
}

/// A number as JSON writes one, so that `007`, `+1` and `nan` stay text.
fn is_number(text: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let unsigned = text.strip_prefix('-').unwrap_or(text);
    let (mantissa, exponent) = match unsigned.split_once(['e', 'E']) {
        Some((mantissa, exponent)) => (mantissa, Some(exponent)),
        None => (unsigned, None),
    };
    let (whole, fraction) = match mantissa.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (mantissa, None),
    };
    let leading_zero = whole.len() > 1 && whole.starts_with('0');
    let exponent_ok = exponent.is_none_or(|e| digits(e.strip_prefix(['+', '-']).unwrap_or(e)));
    digits(whole) && !leading_zero && fraction.is_none_or(digits) && exponent_ok
}

pub(crate) fn open(options: ReadOptions) -> Result<Source> {
    let types = options.types.unwrap_or(Types::Infer);
    let layout: Layout = Place {
        location: options.location,
        path: options.path,
        header: options.header,
        delimiter: options.delimiter,
    }
    .layout()?;
    let (data, name) = match layout.file {
        Some((path, written)) => (Data::File(path), written),
        None => {
            let mut bytes = Vec::new();
            std::io::stdin().read_to_end(&mut bytes)?;
            (Data::Memory(bytes.into()), "standard input".to_string())
        }
    };
    source(
        Input {
            name: name.into(),
            data,
            header: layout.header,
            delimiter: layout.delimiter,
        },
        types == Types::Infer,
    )
}

fn source(input: Input, infer: bool) -> Result<Source> {
    let mut records = input.records()?;
    let mut record = csv::StringRecord::new();
    let names: Vec<String> = if input.header {
        let header = records.headers().map_err(|e| input.error(e))?;
        header.iter().map(str::to_string).collect()
    } else {
        let mut first = input.records()?;
        first.read_record(&mut record).map_err(|e| input.error(e))?;
        vec![String::new(); record.len()]
    };
    if names.is_empty() {
        return Err(PackageError::new(format!("{}: is empty", input.name)));
    }
    let mut columns = vec![Column::default(); names.len()];
    if infer {
        while records
            .read_record(&mut record)
            .map_err(|e| input.error(e))?
        {
            for (column, text) in columns.iter_mut().zip(&record) {
                column.add(text);
            }
        }
    } else {
        // Nothing is read, so any value may be empty.
        columns.fill(Column {
            kind: None,
            empty: true,
        });
    }
    let mut fields: Vec<FieldDef> = Vec::new();
    for (i, (name, column)) in names.into_iter().zip(&columns).enumerate() {
        let name = if name.is_empty() {
            format!("column{}", i + 1)
        } else {
            name
        };
        if fields.iter().any(|f| f.name == name) {
            return Err(PackageError::new(format!(
                "{}:1: two columns named '{name}'",
                input.name
            )));
        }
        fields.push(field(&name, column.ty()));
    }
    let row = NqlType::structure(fields.clone(), false);
    Ok(Source::new(list(row), CsvReader { input, fields }))
}

struct CsvReader {
    input: Input,
    fields: Vec<FieldDef>,
}

impl Reader for CsvReader {
    fn read(&self, _keys: &[Key], _request: &Request, run: &Run) -> Result<Batches> {
        let (input, fields, run) = (self.input.clone(), self.fields.clone(), run.clone());
        let mut records = input.records()?;
        let mut record = csv::StringRecord::new();
        let rows = std::iter::from_fn(move || {
            match records.read_record(&mut record) {
                Ok(true) => {}
                Ok(false) => return None,
                Err(error) => return Some(Err(input.error(error))),
            }
            let line = record.position().map_or(0, |p| p.line());
            let values = fields.iter().zip(&record).map(|(field, text)| {
                value(&field.ty, text).unwrap_or_else(|problem| {
                    let message = format!("{}:{line}: {}: {problem}", input.name, field.name);
                    Value::Error(message.into())
                })
            });
            Some(Ok(Value::Struct(values.collect())))
        });
        // Checked between batches: `from_rows` asks row by row.
        let mut count = 0usize;
        let rows = rows.map(move |row| {
            count += 1;
            if count % nql::package::BATCH_ROWS == 1 && run.is_cancelled() {
                return Err(PackageError::cancelled());
            }
            row
        });
        Ok(Batches::from_rows(rows))
    }

    fn describe(&self, _request: &Request) -> String {
        format!("csv {}", self.input.name)
    }
}

/// An empty field is null.
fn value(ty: &NqlType, text: &str) -> std::result::Result<Value, String> {
    let primitive = ty.kind.as_primitive().expect("a column is a primitive");
    if text.is_empty() {
        return if ty.optional {
            Ok(Value::Null)
        } else {
            Err(format!("empty, and {} is not optional", primitive.name()))
        };
    }
    let text = Value::Text(text.into());
    if *primitive.domain() == Domain::text() {
        return Ok(text);
    }
    convert(&text, &Domain::text(), primitive.domain(), primitive.name())
}
