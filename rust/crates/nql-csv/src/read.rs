use std::fs::File;
use std::io::{BufReader, Cursor, Read};
use std::path::PathBuf;
use std::sync::Arc;

use flate2::read::MultiGzDecoder;
use nql::package::files;
use nql::package::prelude::*;
use nql::package::Result;
use nql::types::decimal::Decimal;
use serde::Deserialize;

use crate::follow::{self, RecordLog};
use crate::{Layout, Place, EXTENSIONS};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReadOptions {
    location: Option<String>,
    path: Option<String>,
    header: Option<bool>,
    delimiter: Option<String>,
    types: Option<Types>,
    #[serde(rename = "type")]
    ty: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Types {
    Infer,
    Text,
}

/// A file, or standard input, which is kept to be read again. Either may be
/// gzipped.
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
        let failed = |e: std::io::Error| PackageError::new(format!("{}: {e}", self.name));
        let mut magic = Vec::new();
        input
            .by_ref()
            .take(2)
            .read_to_end(&mut magic)
            .map_err(failed)?;
        let gzip = magic == [0x1f, 0x8b];
        let mut input: Box<dyn Read + Send> = Box::new(Cursor::new(magic).chain(input));
        if gzip {
            input = Box::new(MultiGzDecoder::new(input));
        }
        // A byte order mark is not part of the first name.
        let mut start = Vec::new();
        input
            .by_ref()
            .take(3)
            .read_to_end(&mut start)
            .map_err(failed)?;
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

/// What a followed file's records are read with.
#[derive(Clone)]
pub(crate) struct Shape {
    /// The file as it was written.
    pub name: Arc<str>,
    pub fields: Vec<FieldDef>,
    pub header: bool,
    pub delimiter: u8,
}

/// The row of one record, which starts at byte `at`.
pub(crate) fn row(shape: &Shape, at: u64, text: &[u8]) -> Result<Value> {
    let wrong = |what: String| PackageError::new(format!("{}: byte {at}: {what}", shape.name));
    let mut records = csv::ReaderBuilder::new()
        .has_headers(false)
        .delimiter(shape.delimiter)
        .from_reader(text);
    let mut record = csv::StringRecord::new();
    let found = records
        .read_record(&mut record)
        .map_err(|e| wrong(e.to_string()))?;
    if !found || record.len() != shape.fields.len() {
        let (found, expected) = (record.len(), shape.fields.len());
        return Err(wrong(format!(
            "{found} fields where {expected} are expected"
        )));
    }
    let place = format!("{}: byte {at}", shape.name);
    Ok(values(&place, &shape.fields, &record))
}

fn values(place: &str, fields: &[FieldDef], record: &csv::StringRecord) -> Value {
    let values = fields.iter().zip(record).map(|(field, text)| {
        value(&field.ty, text).unwrap_or_else(|problem| {
            let message = format!("{place}: {}: {problem}", field.name);
            Value::Error(message.into())
        })
    });
    Value::Struct(values.collect())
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

/// The columns `written` gives, a struct of primitives.
fn columns(written: &str, context: &Context) -> Result<Vec<FieldDef>> {
    let ty = (context.parse_type)(written)?;
    let scalar = |f: &FieldDef| f.ty.kind.as_primitive().is_some();
    match ty.kind.as_struct() {
        Some(record) if record.fields.iter().all(scalar) => Ok(record.fields.clone()),
        _ => Err(PackageError::new(format!(
            "options: 'type' is a struct of the columns, not {written}"
        ))),
    }
}

pub(crate) fn open(options: ReadOptions, context: &Context) -> Result<Source> {
    if options.types.is_some() && options.ty.is_some() {
        return Err(PackageError::new("options: both 'type' and 'types' given"));
    }
    let given = options.ty.map(|ty| columns(&ty, context)).transpose()?;
    let types = options.types.unwrap_or(Types::Infer);
    let layout: Layout = Place {
        location: options.location,
        path: options.path,
        header: options.header,
        delimiter: options.delimiter,
    }
    .layout()?;
    let header = layout.header;
    let input = |data, name: String, delimiter| Input {
        name: name.into(),
        data,
        header,
        delimiter,
    };
    let inputs = match &layout.file {
        Some((path, written)) => {
            let many = files::is_many(written);
            let found = files::find(written, "CSV", &EXTENSIONS)?;
            found
                .into_iter()
                .map(|file| {
                    // One file is named as it was written.
                    let name = match many {
                        true => file.display().to_string(),
                        false => written.clone(),
                    };
                    let file = if many { file } else { path.clone() };
                    let delimiter = layout.delimiter(Some(&file));
                    input(Data::File(file), name, delimiter)
                })
                .collect()
        }
        None => {
            let mut bytes = Vec::new();
            std::io::stdin().read_to_end(&mut bytes)?;
            let data = Data::Memory(bytes.into());
            let delimiter = layout.delimiter(None);
            vec![input(data, "standard input".to_string(), delimiter)]
        }
    };
    // One file that is not packed, whose lines have places to go on from.
    let followed = layout.file.as_ref().and_then(|(path, written)| {
        let plain = !files::is_many(written) && !is_gzip(path);
        plain.then(|| path.clone())
    });
    source(inputs, types == Types::Infer, given, followed)
}

/// The names of an input's columns, empty where it has no header; None for one
/// with nothing in it.
fn names(input: &Input) -> Result<Option<Vec<String>>> {
    let mut records = input.records()?;
    if input.header {
        let header = records.headers().map_err(|e| input.error(e))?;
        let names: Vec<String> = header.iter().map(str::to_string).collect();
        return Ok((!names.is_empty()).then_some(names));
    }
    let mut record = csv::StringRecord::new();
    let any = records
        .read_record(&mut record)
        .map_err(|e| input.error(e))?;
    Ok(any.then(|| vec![String::new(); record.len()]))
}

/// How the columns of `file` differ from those of the first file.
fn differ(first: &[String], more: &[String], file: &Input, one: &Input) -> Result<()> {
    let count = first.len().max(more.len());
    let difference = (0..count).find(|&i| first.get(i) != more.get(i));
    let Some(i) = difference else {
        return Ok(());
    };
    let problem = match (first.get(i), more.get(i)) {
        (Some(name), Some(other)) => format!("column {} is '{other}', but '{name}'", i + 1),
        // Without a header only the number of columns can differ.
        _ if !file.header => {
            let (more, first) = (more.len(), first.len());
            return Err(PackageError::new(format!(
                "{}: {more} columns, but {first} in {}",
                file.name, one.name
            )));
        }
        (Some(name), None) => format!("column '{name}' is missing, which is"),
        (None, Some(other)) => format!("column '{other}' is not"),
        (None, None) => unreachable!("one of them has column {i}"),
    };
    Err(PackageError::new(format!(
        "{}: {problem} in {}",
        file.name, one.name
    )))
}

fn is_gzip(path: &std::path::Path) -> bool {
    let mut magic = [0; 2];
    let read = File::open(path).and_then(|mut file| file.read_exact(&mut magic));
    read.is_ok() && magic == [0x1f, 0x8b]
}

fn source(
    mut inputs: Vec<Input>,
    infer: bool,
    given: Option<Vec<FieldDef>>,
    followed: Option<PathBuf>,
) -> Result<Source> {
    // Every file's columns are those of the first that has any.
    let mut first: Option<(Vec<String>, Input)> = None;
    let mut full = Vec::new();
    for input in inputs.drain(..) {
        let Some(found) = names(&input)? else {
            // Without a header an empty file only has no rows.
            if input.header {
                return Err(PackageError::new(format!("{}: is empty", input.name)));
            }
            first.get_or_insert_with(|| (Vec::new(), input.clone()));
            continue;
        };
        match &first {
            Some((names, one)) if !names.is_empty() => differ(names, &found, &input, one)?,
            _ => first = Some((found, input.clone())),
        }
        full.push(input);
    }
    let (names, one) = first.expect("a location names a file");
    if names.is_empty() {
        return Err(PackageError::new(format!("{}: is empty", one.name)));
    }
    let mut record = csv::StringRecord::new();
    let mut columns = vec![Column::default(); names.len()];
    if given.is_some() {
    } else if infer {
        for input in &full {
            let mut records = input.records()?;
            while records
                .read_record(&mut record)
                .map_err(|e| input.error(e))?
            {
                for (column, text) in columns.iter_mut().zip(&record) {
                    column.add(text);
                }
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
                one.name
            )));
        }
        fields.push(field(&name, column.ty()));
    }
    if let Some(given) = given {
        // With a header, the columns are the fields by name.
        let same = given.len() == fields.len();
        let other = one.header && given.iter().zip(&fields).any(|(a, b)| a.name != b.name);
        if !same || other {
            let names = |fields: &[FieldDef]| {
                let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
                names.join(", ")
            };
            return Err(PackageError::new(format!(
                "{}: the columns are {}, and the type's are {}",
                one.name,
                names(&fields),
                names(&given)
            )));
        }
        fields = given;
    }
    let row = NqlType::structure(fields.clone(), false);
    let followed = followed.map(|path| {
        let shape = Shape {
            name: one.name.clone(),
            fields: fields.clone(),
            header: one.header,
            delimiter: one.delimiter,
        };
        RecordLog { path, shape }
    });
    let reader = CsvReader {
        inputs: full,
        fields,
        followed,
    };
    Ok(Source::new(list(row), reader))
}

struct CsvReader {
    inputs: Vec<Input>,
    fields: Vec<FieldDef>,
    followed: Option<RecordLog>,
}

impl CsvReader {
    fn row(input: &Input, fields: &[FieldDef], record: &csv::StringRecord) -> Value {
        let line = record.position().map_or(0, |p| p.line());
        values(&format!("{}:{line}", input.name), fields, record)
    }
}

impl Reader for CsvReader {
    fn read(&self, _keys: &[Key], _request: &Request, run: &Run) -> Result<Batches> {
        let (fields, run) = (self.fields.clone(), run.clone());
        // The files are opened one after the other.
        let mut inputs = self.inputs.clone().into_iter();
        let mut current: Option<(Input, Records)> = None;
        let mut record = csv::StringRecord::new();
        let mut done = false;
        let rows = std::iter::from_fn(move || {
            while !done {
                let Some((input, records)) = &mut current else {
                    let input = inputs.next()?;
                    match input.records() {
                        Ok(records) => current = Some((input, records)),
                        Err(error) => {
                            done = true;
                            return Some(Err(error));
                        }
                    }
                    continue;
                };
                match records.read_record(&mut record) {
                    Ok(true) => return Some(Ok(CsvReader::row(input, &fields, &record))),
                    Ok(false) => current = None,
                    Err(error) => {
                        done = true;
                        return Some(Err(input.error(error)));
                    }
                }
            }
            None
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

    fn feed(&self) -> Option<Feed> {
        self.followed.clone().map(follow::feed)
    }

    fn describe(&self, _request: &Request) -> String {
        let more = match self.inputs.len() {
            0 | 1 => String::new(),
            count => format!(" and {} more", count - 1),
        };
        let name = self.inputs.first().map_or("", |input| &input.name);
        format!("csv {name}{more}")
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
    primitive.read(&text, &Domain::text())
}
