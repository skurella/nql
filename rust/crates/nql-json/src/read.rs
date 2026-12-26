//! Opening a source: how its rows are framed, and their type.

use std::time::Duration;

use nql::package::prelude::*;
use nql::package::{Result, BATCH_ROWS};

use crate::infer::Shape;
use crate::input::{detect, document_framing, Framing, Input, Next, Rows};
use crate::parse::Fit;
use crate::{InferOption, ReadOptions};

/// How often a followed file is looked at.
const POLL: Duration = Duration::from_millis(50);

/// One input and how it holds its rows.
#[derive(Clone)]
struct FilePart {
    input: Input,
    framing: Framing,
}

/// A source of `inputs`, in order. Where they are `many`, as a glob names them,
/// the source is one list: of each file's lines, of the elements of an array
/// document, and of any other document.
pub(crate) fn open(
    context: &Context,
    inputs: Vec<Input>,
    many: bool,
    options: ReadOptions,
) -> Result<Source> {
    let infer = match options.infer {
        None | Some(InferOption::All(false)) => None,
        Some(InferOption::All(true)) => Some(u64::MAX),
        Some(InferOption::Rows(rows)) => Some(rows),
    };
    if options.ty.is_some() && infer.is_some() {
        return Err(PackageError::new("options: both 'type' and 'infer' given"));
    }
    if many && options.follow {
        return Err(PackageError::new("options: 'follow' reads one file"));
    }
    let parts = inputs
        .into_iter()
        .map(|input| part(input, &options))
        .collect::<Result<Vec<_>>>()?;
    // A stream's end is the writer closing it, so there is nothing to wait for.
    let follow = options.follow && !parts.iter().any(|p| p.input.is_stream());
    // Where the source is one document and not a list of rows.
    let one = !many && parts[0].framing == Framing::One;

    let (row, fit) = match (&options.ty, infer) {
        (Some(text), _) => ((context.parse_type)(text)?, Fit { strict: false }),
        (None, Some(rows)) => (inferred(&parts, rows, follow)?, Fit { strict: true }),
        (None, None) => {
            let dynamic = primitive(&PrimitiveType::new("dynamic"));
            if let [part] = parts.as_slice() {
                if !many && matches!(part.framing, Framing::Array | Framing::One) {
                    return loaded(part, dynamic);
                }
            }
            // Of lines nothing is read, so a null one is not known of: it is an
            // error value. A type `dynamic?` reads it as null. Documents are
            // read to know whether one holds a null.
            let mut row = dynamic;
            for part in &parts {
                if matches!(part.framing, Framing::Array | Framing::One) && holds_null(part)? {
                    row = optional(row);
                    break;
                }
            }
            (row, Fit { strict: false })
        }
    };
    let ty = if one { row.clone() } else { list(row.clone()) };
    let reader = JsonReader {
        parts,
        row,
        fit,
        follow,
    };
    Ok(Source::new(ty, reader))
}

fn part(mut input: Input, options: &ReadOptions) -> Result<FilePart> {
    let extension = input.extension();
    let by_extension = matches!(extension.as_deref(), Some("ndjson" | "jsonl"));
    let framing = match options.lines {
        Some(false) if options.follow => {
            return Err(PackageError::new("options: 'follow' reads lines"))
        }
        Some(false) => document_framing(&input)?,
        Some(true) => Framing::Lines,
        None if by_extension || options.follow => Framing::Lines,
        None => detect(&input, extension.as_deref())?,
    };
    // A document is read more than once; a stream of rows only once.
    if input.is_stream() && matches!(framing, Framing::Array | Framing::One) {
        input = input.into_memory()?;
    }
    // A file that is not there fails now, not in the query.
    if !input.is_stream() {
        input.peek()?;
    }
    Ok(FilePart { input, framing })
}

/// The one document of a source, read whole, to know whether it holds a null.
fn loaded(part: &FilePart, dynamic: NqlType) -> Result<Source> {
    let mut rows = Rows::new(&part.input, part.input.read()?, part.framing);
    let mut values = Vec::new();
    while let Next::Row(value) = rows.next(|parser| parser.value())? {
        values.push(value);
    }
    let row = if values.contains(&Value::Null) {
        optional(dynamic)
    } else {
        dynamic
    };
    let (ty, value, how) = match part.framing {
        Framing::One => (row, values.pop().expect("a document"), "document"),
        _ => (list(row), Value::List(values), "array"),
    };
    let described = format!("json {} ({how})", part.input.name);
    Ok(Source::loaded(ty, value, described))
}

fn holds_null(part: &FilePart) -> Result<bool> {
    let mut rows = Rows::new(&part.input, part.input.read()?, part.framing);
    while let Next::Row(value) = rows.next(|parser| parser.value())? {
        if value == Value::Null {
            return Ok(true);
        }
    }
    Ok(false)
}

fn inferred(parts: &[FilePart], mut count: u64, follow: bool) -> Result<NqlType> {
    let mut shape = Shape::default();
    for part in parts {
        let mut rows = Rows::new(&part.input, part.input.peek()?, part.framing);
        rows.follow = follow;
        while count > 0 {
            match rows.next(|parser| parser.value())? {
                Next::Row(value) => shape.add(&value),
                Next::End | Next::Wait => break,
            }
            count -= 1;
        }
    }
    Ok(shape.ty())
}

struct JsonReader {
    parts: Vec<FilePart>,
    row: NqlType,
    fit: Fit,
    follow: bool,
}

impl Reader for JsonReader {
    fn read(&self, _keys: &[Key], request: &Request, run: &Run) -> Result<Batches> {
        let (row, fit, run) = (self.row.clone(), self.fit, run.clone());
        let follow = self.follow;
        // Rows of a pipe are passed on as they come, not held for a whole batch.
        let live = self.parts.iter().any(|p| p.input.is_stream());
        // The files are opened one after the other.
        let mut parts = self.parts.clone().into_iter();
        let mut current: Option<Rows> = None;
        let mut failed = None;
        let mut done = false;
        Ok(Batches::new(std::iter::from_fn(move || {
            let mut batch = Vec::new();
            while !done && batch.len() < BATCH_ROWS {
                if run.is_cancelled() {
                    done = true;
                    failed = Some(PackageError::cancelled());
                    batch.clear();
                    break;
                }
                let Some(rows) = &mut current else {
                    let Some(part) = parts.next() else {
                        done = true;
                        break;
                    };
                    match part.input.read() {
                        Ok(bytes) => {
                            let mut rows = Rows::new(&part.input, bytes, part.framing);
                            rows.follow = follow;
                            current = Some(rows);
                        }
                        Err(error) => {
                            failed = Some(error);
                            done = true;
                        }
                    }
                    continue;
                };
                match rows.next(|parser| parser.typed(&row, fit)) {
                    Ok(Next::Row(value)) => {
                        batch.push(value);
                        if live && !rows.has_buffered() {
                            break;
                        }
                    }
                    Ok(Next::End) => current = None,
                    Ok(Next::Wait) if batch.is_empty() => std::thread::sleep(POLL),
                    Ok(Next::Wait) => break,
                    Err(error) => {
                        failed = Some(error);
                        done = true;
                    }
                }
            }
            if batch.is_empty() {
                return failed.take().map(Err);
            }
            Some(Ok(Batch::of_rows(batch)))
        }))
        .limited(request.limit))
    }
    /// A limit, which ends the reading; rows keep the fields not used.
    fn accept(&self, request: &Request) -> Accept {
        match request.asks_only(&[Part::Limit, Part::Fields]) {
            true => Accept::Exactly,
            false => Accept::No,
        }
    }

    /// What follows a file of lines; not several files.
    fn feed(&self) -> Option<Feed> {
        match self.parts.as_slice() {
            [part] if matches!(part.framing, Framing::Lines) => {
                crate::feed::feed(&part.input, &self.row, self.fit)
            }
            _ => None,
        }
    }

    fn describe(&self, request: &Request) -> String {
        let first = &self.parts[0];
        let framing = match first.framing {
            Framing::Lines => "lines",
            Framing::Values => "values",
            Framing::Array => "array",
            Framing::One => "document",
        };
        let follow = if self.follow { ", followed" } else { "" };
        let limit = request.limit.and_then(|limit| limit.take);
        let limit = limit.map_or_else(String::new, |take| format!(", at most {take}"));
        let more = match self.parts.len() - 1 {
            0 => String::new(),
            more => format!(" and {more} more"),
        };
        let name = &first.input.name;
        format!("json {name}{more} ({framing}{follow}){limit}")
    }
}
