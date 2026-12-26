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

pub(crate) fn open(context: &Context, mut input: Input, options: ReadOptions) -> Result<Source> {
    let infer = match options.infer {
        None | Some(InferOption::All(false)) => None,
        Some(InferOption::All(true)) => Some(u64::MAX),
        Some(InferOption::Rows(rows)) => Some(rows),
    };
    if options.ty.is_some() && infer.is_some() {
        return Err(PackageError::new("options: both 'type' and 'infer' given"));
    }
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
    // A stream's end is the writer closing it, so there is nothing to wait for.
    let follow = options.follow && !input.is_stream();
    // A document is read more than once; a stream of rows only once.
    if input.is_stream() && matches!(framing, Framing::Array | Framing::One) {
        input = input.into_memory()?;
    }
    // A file that is not there fails now, not in the query.
    if !input.is_stream() {
        input.peek()?;
    }

    let mut loaded = None;
    let (row, fit) = match (&options.ty, infer) {
        (Some(text), _) => ((context.parse_type)(text)?, Fit { strict: false }),
        (None, Some(rows)) => (
            inferred(&input, framing, rows, follow)?,
            Fit { strict: true },
        ),
        (None, None) => {
            let dynamic = primitive(&PrimitiveType::new("dynamic"));
            let row = match framing {
                // Nothing is read, so a null line is not known of: it is an
                // error value. A type `dynamic?` reads it as null.
                Framing::Lines | Framing::Values => dynamic,
                // A document is read to know whether it holds a null.
                Framing::Array | Framing::One => {
                    let mut values = all(&input, framing)?;
                    let null = values.contains(&Value::Null);
                    loaded = Some(match framing {
                        Framing::One => values.pop().expect("a document"),
                        _ => Value::List(values),
                    });
                    if null {
                        optional(dynamic)
                    } else {
                        dynamic
                    }
                }
            };
            (row, Fit { strict: false })
        }
    };
    let ty = match framing {
        Framing::One => row.clone(),
        _ => list(row.clone()),
    };
    if let Some(value) = loaded {
        let how = match framing {
            Framing::One => "document",
            _ => "array",
        };
        return Ok(Source::loaded(
            ty,
            value,
            format!("json {} ({how})", input.name),
        ));
    }
    let reader = JsonReader {
        input,
        framing,
        row,
        fit,
        follow,
    };
    Ok(Source::new(ty, reader))
}

/// Every row of a document, as dynamic values.
fn all(input: &Input, framing: Framing) -> Result<Vec<Value>> {
    let mut rows = Rows::new(input, input.read()?, framing);
    let mut values = Vec::new();
    while let Next::Row(value) = rows.next(|parser| parser.value())? {
        values.push(value);
    }
    Ok(values)
}

fn inferred(input: &Input, framing: Framing, count: u64, follow: bool) -> Result<NqlType> {
    let mut rows = Rows::new(input, input.peek()?, framing);
    rows.follow = follow;
    let mut shape = Shape::default();
    for _ in 0..count {
        match rows.next(|parser| parser.value())? {
            Next::Row(value) => shape.add(&value),
            Next::End | Next::Wait => break,
        }
    }
    Ok(shape.ty())
}

struct JsonReader {
    input: Input,
    framing: Framing,
    row: NqlType,
    fit: Fit,
    follow: bool,
}

impl Reader for JsonReader {
    fn read(&self, _keys: &[Key], request: &Request, run: &Run) -> Result<Batches> {
        let mut rows = Rows::new(&self.input, self.input.read()?, self.framing);
        rows.follow = self.follow;
        let (row, fit, run) = (self.row.clone(), self.fit, run.clone());
        // Rows of a pipe are passed on as they come, not held for a whole batch.
        let live = self.input.is_stream();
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
                match rows.next(|parser| parser.typed(&row, fit)) {
                    Ok(Next::Row(value)) => {
                        batch.push(value);
                        if live && !rows.has_buffered() {
                            break;
                        }
                    }
                    Ok(Next::End) => done = true,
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

    fn describe(&self, request: &Request) -> String {
        let framing = match self.framing {
            Framing::Lines => "lines",
            Framing::Values => "values",
            Framing::Array => "array",
            Framing::One => "document",
        };
        let follow = if self.follow { ", followed" } else { "" };
        let limit = request.limit.and_then(|limit| limit.take);
        let limit = limit.map_or_else(String::new, |take| format!(", at most {take}"));
        format!("json {} ({framing}{follow}){limit}", self.input.name)
    }
}
