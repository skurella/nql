//! A query's result on standard output, in one of the formats.

use std::io::{self, BufWriter, IsTerminal, Write};

use nql::package::list;
use nql::package::prelude::*;
use nql::plan::dynamic::dynamic_type;
use nql::session::{Prepared, Session};
use nql::types::element::Kind;
use nql_json::{to_json, Style};

use crate::args::Format;
use crate::failure::{Failure, Result};
use crate::layout::{flat_width, render, tree, Node, Paint, WIDTH};
use crate::table;

/// The row type where `ty` is a list that is there, whose rows can be printed
/// as they come.
fn row_type(ty: &NqlType) -> Option<&NqlType> {
    match &ty.kind {
        Kind::List(list) if !ty.optional => Some(&list.item),
        _ => None,
    }
}

/// The rows of a list, batch by batch; of anything else the one value.
struct Rows<'a> {
    ty: &'a NqlType,
    is_list: bool,
}

fn rows(ty: &NqlType) -> Rows<'_> {
    match row_type(ty) {
        Some(item) => Rows {
            ty: item,
            is_list: true,
        },
        None => Rows { ty, is_list: false },
    }
}

/// Calls `with` for each batch of the result.
fn each(
    prepared: &Prepared,
    run: &Run,
    mut with: impl FnMut(Vec<Value>) -> Result<()>,
) -> Result<()> {
    if row_type(prepared.ty()).is_some() {
        for batch in prepared.batches_in(run.clone()) {
            with(batch?)?;
        }
        return Ok(());
    }
    with(vec![prepared.run_in(run.clone())?])
}

/// A JSON array written as its elements come: on one line where that fits.
struct Array<'a> {
    paint: Paint,
    out: &'a mut dyn Write,
    /// Elements not yet written, while they may still fit on one line.
    held: Vec<Node>,
    width: usize,
    open: bool,
}

impl Array<'_> {
    fn element(&mut self, node: &Node, first: bool) -> io::Result<()> {
        let mut text = String::new();
        if !first {
            text.push(',');
        }
        text.push_str("\n  ");
        // The comma of the last element is not there, which only matters at
        // the width exactly.
        render(node, self.paint, 2, 2, 1, &mut text);
        self.out.write_all(text.as_bytes())
    }

    fn push(&mut self, node: Node) -> io::Result<()> {
        if self.open {
            return self.element(&node, false);
        }
        self.width += usize::from(!self.held.is_empty()) * 2 + flat_width(&node, WIDTH);
        self.held.push(node);
        if self.width > WIDTH {
            self.start()?;
        }
        Ok(())
    }

    fn start(&mut self) -> io::Result<()> {
        self.open = true;
        self.out.write_all(b"[")?;
        for (i, node) in std::mem::take(&mut self.held).iter().enumerate() {
            self.element(node, i == 0)?;
        }
        Ok(())
    }

    fn finish(mut self) -> io::Result<()> {
        if self.open {
            return self.out.write_all(b"\n]\n");
        }
        let mut text = String::new();
        render(
            &Node::List(std::mem::take(&mut self.held)),
            self.paint,
            0,
            0,
            0,
            &mut text,
        );
        writeln!(self.out, "{text}")
    }
}

fn json(prepared: &Prepared, paint: Paint, run: &Run, out: &mut dyn Write) -> Result<()> {
    let result = rows(prepared.ty());
    if !result.is_list {
        let value = prepared.run_in(run.clone())?;
        let mut text = String::new();
        render(&tree(result.ty, &value), paint, 0, 0, 0, &mut text);
        writeln!(out, "{text}")?;
        return Ok(());
    }
    let mut array = Array {
        paint,
        out,
        held: Vec::new(),
        width: 0,
        open: false,
    };
    each(prepared, run, |batch| {
        for row in batch {
            array.push(tree(result.ty, &row))?;
        }
        array.out.flush()?;
        Ok(())
    })?;
    array.finish()?;
    Ok(())
}

fn ndjson(prepared: &Prepared, run: &Run, out: &mut dyn Write) -> Result<()> {
    let result = rows(prepared.ty());
    each(prepared, run, |batch| {
        for row in batch {
            writeln!(out, "{}", to_json(result.ty, &row, Style::Compact))?;
        }
        out.flush()?;
        Ok(())
    })
}

/// A text as it is; anything else as JSON.
fn raw_value(ty: &NqlType, value: &Value) -> String {
    match value {
        Value::Text(text) => text.to_string(),
        other => {
            let json = to_json(ty, other, Style::Compact);
            match json.strip_prefix('"').and_then(|j| j.strip_suffix('"')) {
                // A date or a timestamp, which JSON writes as a text.
                Some(bare) => bare.to_string(),
                None => json,
            }
        }
    }
}

fn raw(prepared: &Prepared, run: &Run, out: &mut dyn Write) -> Result<()> {
    let result = rows(prepared.ty());
    each(prepared, run, |batch| {
        for row in batch {
            match &row {
                // A list of its own, one element per line.
                Value::List(items) if !result.is_list => {
                    let item = match &result.ty.kind {
                        Kind::List(list) => (*list.item).clone(),
                        _ => dynamic_type(true),
                    };
                    for value in items {
                        writeln!(out, "{}", raw_value(&item, value))?;
                    }
                }
                value => writeln!(out, "{}", raw_value(result.ty, value))?,
            }
        }
        out.flush()?;
        Ok(())
    })
}

/// All the rows, with objects of a dynamic result made into structs of one set
/// of columns: every key, in the order first seen.
pub fn columns(ty: &NqlType, values: Vec<Value>) -> (NqlType, Vec<Value>) {
    let dynamic = matches!(&ty.kind, Kind::Primitive(p) if *p.domain() == Domain::Dynamic);
    let objects = values
        .iter()
        .all(|v| matches!(v, Value::Object(_) | Value::Null));
    if !dynamic || !objects || values.iter().all(|v| *v == Value::Null) {
        return (ty.clone(), values);
    }
    let mut keys: Vec<String> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for value in &values {
        if let Value::Object(object) = value {
            for (key, _) in object.iter() {
                if seen.insert(key.to_string()) {
                    keys.push(key.to_string());
                }
            }
        }
    }
    let rows = values
        .into_iter()
        .map(|value| match value {
            Value::Object(object) => Value::Struct(
                keys.iter()
                    .map(|key| object.get(key).cloned().unwrap_or(Value::Null))
                    .collect(),
            ),
            other => other,
        })
        .collect();
    let fields = keys
        .iter()
        .map(|key| field(key, dynamic_type(true)))
        .collect();
    (NqlType::structure(fields, ty.optional), rows)
}

fn collect(prepared: &Prepared, run: &Run) -> Result<(NqlType, Vec<Value>, bool)> {
    let result = rows(prepared.ty());
    let mut all = Vec::new();
    each(prepared, run, |batch| {
        all.extend(batch);
        Ok(())
    })?;
    let (ty, all) = columns(result.ty, all);
    Ok((ty, all, result.is_list))
}

/// CSV is the CSV package's to write.
fn csv(session: &Session, prepared: &Prepared, run: &Run) -> Result<()> {
    let (ty, all, is_list) = collect(prepared, run)?;
    if !is_list && !matches!(ty.kind, Kind::Struct(_) | Kind::Primitive(_)) {
        return Err(Failure::source(
            "CSV holds rows; this result is no list of them",
        ));
    }
    let package = session
        .packages()
        .iter()
        .find(|p| p.manifest().name == "csv")
        .expect("the CSV package");
    let mut writer = package.create(Options::new())?;
    let written = writer
        .begin(&list(ty))
        .and_then(|()| writer.write(all))
        .and_then(|()| writer.finish().map(|_| ()));
    written.map_err(|error| {
        writer.abort();
        if error.0.contains("Broken pipe") {
            return Failure::from(io::Error::from(io::ErrorKind::BrokenPipe));
        }
        let mut message = error.0;
        let nested = [
            "CSV cannot hold",
            "cannot write a struct",
            "cannot write a list",
        ];
        if nested.iter().any(|start| message.starts_with(start)) {
            message.push_str("\nCSV has one value per cell: pick scalar fields, or use -t ndjson");
        }
        Failure::source(message)
    })
}

/// `value`, of `ty`, as a table at most `width` wide.
pub fn table_text(ty: &NqlType, value: Value, paint: Paint, width: Option<usize>) -> String {
    let result = rows(ty);
    let all = match value {
        Value::List(items) if result.is_list => items,
        one => vec![one],
    };
    let (item, all) = columns(result.ty, all);
    let mut out = Vec::new();
    table::write(&mut out, &item, &all, result.is_list, paint, width).expect("writing to memory");
    String::from_utf8_lossy(&out).into_owned()
}

/// Prints the result of `prepared` in `format`.
pub fn print(
    session: &Session,
    prepared: &Prepared,
    format: Format,
    paint: Paint,
    run: &Run,
) -> Result<()> {
    let stdout = io::stdout();
    let terminal = stdout.is_terminal();
    let mut out = BufWriter::new(stdout.lock());
    match format {
        Format::Json => json(prepared, paint, run, &mut out)?,
        Format::Ndjson => ndjson(prepared, run, &mut out)?,
        Format::Raw => raw(prepared, run, &mut out)?,
        Format::Changes => {
            drop(out);
            let package = session
                .packages()
                .iter()
                .find(|p| p.manifest().name == "changes")
                .expect("the changes package");
            let mut writer = package.create(Options::new())?;
            prepared.write_in(writer.as_mut(), run.clone())?;
            return Ok(());
        }
        Format::Csv => {
            drop(out);
            return csv(session, prepared, run);
        }
        Format::Table => {
            let (ty, all, is_list) = collect(prepared, run)?;
            let width = terminal
                .then(terminal_size::terminal_size)
                .flatten()
                .map(|(width, _)| usize::from(width.0));
            table::write(&mut out, &ty, &all, is_list, paint, width)?;
        }
    }
    out.flush()?;
    Ok(())
}
