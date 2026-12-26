//! Writing values as JSON.

use std::fmt::Write as _;
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::PathBuf;

use flate2::write::GzEncoder;
use flate2::Compression;
use nql::package::prelude::*;
use nql::package::{path_of, Result};
use nql::types::domain::text_form;
use nql::types::element::Kind;
use serde::Deserialize;

use crate::input::extension;

/// Over several lines with an indent of two, or without spaces.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Style {
    #[default]
    Pretty,
    Compact,
}

/// `value`, of `ty`, as JSON. Object keys are in the type's field order.
/// Decimals keep their digits, timestamps and dates are ISO 8601 text, bytes
/// are base64, NaN and infinities are null. An error value, which JSON has no
/// form for, is written as `{"error": "…"}`.
pub fn to_json(ty: &NqlType, value: &Value, style: Style) -> String {
    let mut printer = Printer::new(style);
    printer.value(Some(ty), value, 0);
    printer.out
}

struct Printer {
    out: String,
    style: Style,
    /// The first error value written.
    error: Option<String>,
}

impl Printer {
    fn new(style: Style) -> Printer {
        Printer {
            out: String::new(),
            style,
            error: None,
        }
    }

    /// `ty` is None inside a dynamic value, which describes itself.
    fn value(&mut self, ty: Option<&NqlType>, value: &Value, indent: usize) {
        let primitive = ty.and_then(|ty| ty.kind.as_primitive());
        match value {
            Value::Null => self.out.push_str("null"),
            Value::Bool(b) => self.out.push_str(if *b { "true" } else { "false" }),
            Value::Int(n) => {
                let _ = write!(self.out, "{n}");
            }
            Value::Decimal(d) => {
                let _ = write!(self.out, "{d}");
            }
            Value::Float(x) if !x.is_finite() => self.out.push_str("null"),
            Value::Float(_) => {
                // An `f32` has fewer digits than the `f64` that holds it.
                let narrow = Domain::Float { bits: 32 };
                let is_narrow = primitive.is_some_and(|p| *p.domain() == narrow);
                let domain = if is_narrow {
                    narrow
                } else {
                    Domain::Float { bits: 64 }
                };
                self.out.push_str(&text_form(value, &domain));
            }
            Value::Text(text) => self.string(text),
            Value::Bytes(bytes) => {
                self.out.push('"');
                write_base64(bytes, &mut self.out);
                self.out.push('"');
            }
            Value::Date(_) => self.string(&text_form(value, &Domain::Date)),
            Value::Timestamp(t) => {
                let zoned = primitive
                    .is_some_and(|p| matches!(p.domain(), Domain::Timestamp { zoned: true, .. }));
                self.string(&t.format(zoned));
            }
            Value::Type(t) => self.string(&t.to_string()),
            Value::List(items) => {
                let element = ty.and_then(|ty| match &ty.kind {
                    Kind::List(list) => Some(&*list.item),
                    _ => None,
                });
                let items = items.iter().map(|item| (None, element, item));
                self.container(['[', ']'], items, indent);
            }
            Value::Struct(values) => {
                let record = ty.and_then(|ty| ty.kind.as_struct());
                let fields = record.map_or(&[][..], |record| &record.fields);
                let items = fields
                    .iter()
                    .zip(values)
                    .map(|(field, value)| (Some(field.name.as_str()), Some(&field.ty), value));
                self.container(['{', '}'], items, indent);
            }
            Value::Object(object) => {
                let items = object.iter().map(|(key, value)| (Some(key), None, value));
                self.container(['{', '}'], items, indent);
            }
            Value::Error(message) => {
                self.error.get_or_insert_with(|| message.to_string());
                let entry = Value::Text(message.clone());
                self.container(
                    ['{', '}'],
                    std::iter::once((Some("error"), None, &entry)),
                    indent,
                );
            }
        }
    }

    fn container<'a>(
        &mut self,
        [open, close]: [char; 2],
        items: impl Iterator<Item = (Option<&'a str>, Option<&'a NqlType>, &'a Value)>,
        indent: usize,
    ) {
        self.out.push(open);
        let mut any = false;
        for (key, ty, value) in items {
            if any {
                self.out.push(',');
            }
            any = true;
            self.line(indent + 1);
            if let Some(key) = key {
                self.string(key);
                self.out.push(':');
                if self.style == Style::Pretty {
                    self.out.push(' ');
                }
            }
            self.value(ty, value, indent + 1);
        }
        if any {
            self.line(indent);
        }
        self.out.push(close);
    }

    fn line(&mut self, indent: usize) {
        if self.style == Style::Pretty {
            self.out.push('\n');
            self.out.extend(std::iter::repeat_n("  ", indent));
        }
    }

    fn string(&mut self, text: &str) {
        write_string(&mut self.out, text);
    }
}

/// `text` as a JSON string, appended to `out`.
pub fn write_string(out: &mut String, text: &str) {
    out.push('"');
    let mut rest = text;
    while let Some(at) = rest
        .bytes()
        .position(|b| b < 0x20 || b == b'"' || b == b'\\')
    {
        out.push_str(&rest[..at]);
        match rest.as_bytes()[at] {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b'\t' => out.push_str("\\t"),
            control => {
                let _ = write!(out, "\\u{control:04x}");
            }
        }
        rest = &rest[at + 1..];
    }
    out.push_str(rest);
    out.push('"');
}

/// `bytes` in base64, appended to `out`.
pub fn write_base64(bytes: &[u8], out: &mut String) {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    for chunk in bytes.chunks(3) {
        let mut three = [0; 3];
        three[..chunk.len()].copy_from_slice(chunk);
        let bits = u32::from_be_bytes([0, three[0], three[1], three[2]]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(DIGITS[(bits >> (18 - 6 * i)) as usize & 63] as char);
            } else {
                out.push('=');
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WriteOptions {
    location: Option<String>,
    path: Option<String>,
    lines: Option<bool>,
    #[serde(default)]
    compact: bool,
}

/// A file of lines that rows are appended to; None: the options name no file
/// of lines that could be.
pub(crate) fn keep(options: Options) -> Result<Option<Box<dyn Replica>>> {
    let options: WriteOptions = options.parse()?;
    let location = crate::location(options.location, options.path)?;
    let Some(name) = location.filter(|l| l != "-") else {
        return Ok(None);
    };
    let path = path_of(&name);
    let extension = extension(&path);
    let lines = options
        .lines
        .unwrap_or(matches!(extension.as_deref(), Some("ndjson" | "jsonl")));
    let gzip = path.extension().is_some_and(|e| e == "gz");
    let keeps = lines && !gzip;
    Ok(keeps.then(|| Box::new(crate::keep::Lines::new(path, name)) as Box<dyn Replica>))
}

pub(crate) fn create(options: Options) -> Result<Box<dyn Writer>> {
    let options: WriteOptions = options.parse()?;
    let location = crate::location(options.location, options.path)?;
    let target = location.filter(|l| l != "-").map(|l| (path_of(&l), l));
    let by_extension = target
        .as_ref()
        .is_some_and(|(path, _)| matches!(extension(path).as_deref(), Some("ndjson" | "jsonl")));
    let lines = options.lines.unwrap_or(by_extension);
    let style = if lines || options.compact {
        Style::Compact
    } else {
        Style::Pretty
    };
    Ok(Box::new(JsonWriter {
        target,
        file: None,
        out: None,
        lines,
        style,
        ty: None,
        rows: 0,
        started: false,
        null: false,
    }))
}

enum Out {
    Standard(io::Stdout),
    File(BufWriter<File>),
    Gzip(Box<GzEncoder<BufWriter<File>>>),
}

impl Out {
    fn writer(&mut self) -> &mut dyn Write {
        match self {
            Out::Standard(out) => out,
            Out::File(out) => out,
            Out::Gzip(out) => out,
        }
    }

    /// Writes all that is held back.
    fn close(self) -> io::Result<()> {
        match self {
            Out::Standard(mut out) => out.flush(),
            Out::File(mut out) => out.flush(),
            Out::Gzip(out) => out.finish()?.flush(),
        }
    }
}

struct JsonWriter {
    /// The path, and as it was written; None for standard output.
    target: Option<(PathBuf, String)>,
    /// The file being written, until it is whole.
    file: Option<AtomicFile>,
    out: Option<Out>,
    lines: bool,
    style: Style,
    ty: Option<NqlType>,
    rows: u64,
    /// Whether the opening of a list is written, and whether the result is
    /// the null list, which has none.
    started: bool,
    null: bool,
}

impl JsonWriter {
    fn failed(&self, error: impl std::fmt::Display) -> PackageError {
        let name = self
            .target
            .as_ref()
            .map_or("standard output", |(_, name)| name);
        PackageError::new(format!("writing {name}: {error}"))
    }

    /// Writes what comes before a list's first element, once.
    fn start(&mut self) -> Result<()> {
        if self.started || self.null {
            return Ok(());
        }
        self.started = true;
        if self.is_list() && !self.lines {
            self.put("[")?;
        }
        Ok(())
    }

    fn put(&mut self, text: &str) -> Result<()> {
        let out = self.out.as_mut().expect("begin was called");
        let written = out.writer().write_all(text.as_bytes());
        written.map_err(|e| self.failed(e))
    }

    fn is_list(&self) -> bool {
        let ty = self.ty.as_ref().expect("begin was called");
        matches!(ty.kind, Kind::List(_))
    }

    fn open(&mut self) -> io::Result<Out> {
        let Some((path, _)) = &self.target else {
            return Ok(Out::Standard(io::stdout()));
        };
        let (atomic, file) = AtomicFile::create(path)?;
        let file = BufWriter::new(file);
        self.file = Some(atomic);
        let gzip = path.extension().is_some_and(|e| e == "gz");
        Ok(if gzip {
            Out::Gzip(Box::new(GzEncoder::new(file, Compression::default())))
        } else {
            Out::File(file)
        })
    }
}

impl Writer for JsonWriter {
    fn begin(&mut self, ty: &NqlType) -> Result<()> {
        self.ty = Some(ty.clone());
        let out = self.open().map_err(|e| self.failed(e))?;
        self.out = Some(out);
        Ok(())
    }

    fn null(&mut self) -> Result<bool> {
        // NDJSON has lines of elements, and none for null.
        if self.lines {
            return Ok(false);
        }
        self.put("null\n")?;
        self.null = true;
        Ok(true)
    }

    fn write(&mut self, rows: Vec<Value>) -> Result<()> {
        self.start()?;
        let list = self.is_list();
        let ty = self.ty.clone().expect("begin was called");
        let ty = match &ty.kind {
            Kind::List(list) => &*list.item,
            _ => &ty,
        };
        let indent = usize::from(list && !self.lines);
        let mut printer = Printer::new(self.style);
        for row in rows {
            if list && !self.lines {
                if self.rows > 0 {
                    printer.out.push(',');
                }
                printer.line(indent);
            }
            printer.value(Some(ty), &row, indent);
            if let Some(error) = &printer.error {
                return Err(PackageError::new(format!(
                    "cannot write an error value: {error}"
                )));
            }
            if self.lines || !list {
                printer.out.push('\n');
            }
            self.rows += 1;
            // A large batch is not held as text all at once.
            if printer.out.len() > 1 << 16 {
                self.put(&printer.out)?;
                printer.out.clear();
            }
        }
        self.put(&printer.out)?;
        let out = self.out.as_mut().expect("begin was called");
        // A reader of standard output sees rows as they come.
        let flushed = match out {
            Out::Standard(out) => out.flush(),
            _ => Ok(()),
        };
        flushed.map_err(|e| self.failed(e))
    }

    fn finish(&mut self) -> Result<Written> {
        self.start()?;
        if self.is_list() && !self.lines && !self.null {
            let own_line = self.rows > 0 && self.style == Style::Pretty;
            self.put(if own_line { "\n]\n" } else { "]\n" })?;
        }
        let out = self.out.take().expect("begin was called");
        out.close().map_err(|e| self.failed(e))?;
        if let Some(file) = self.file.take() {
            file.commit().map_err(|e| self.failed(e))?;
        }
        Ok(Written {
            rows: self.rows,
            to: self.target.as_ref().map(|(_, name)| name.clone()),
        })
    }

    fn abort(&mut self) {
        self.out = None;
        self.file = None;
    }
}
