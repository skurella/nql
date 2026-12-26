//! A query's result on standard output, in one of the formats.

use std::io::{self, BufWriter, IsTerminal, Write};
use std::time::Duration;

use nql::change::{Change, Entry, Held, Key};
use nql::package::list;
use nql::package::prelude::*;
use nql::plan::dynamic::dynamic_type;
use nql::session::{Following, Prepared, Session};
use nql::types::element::Kind;
use nql_json::{to_json, Style};

use crate::args::Format;
use crate::failure::{Failure, Result};
use crate::layout::{flat_width, render, tree, Node, Paint, WIDTH};
use crate::table;

/// The row type where `ty` is a list, one that may be null too.
fn row_type(ty: &NqlType) -> Option<&NqlType> {
    match &ty.kind {
        Kind::List(list) => Some(&list.item),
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

/// The value of a result that is not a list. Batches, so that a total over a
/// source that streams holds one batch at a time.
fn single(prepared: &Prepared, run: &Run) -> Result<Value> {
    let mut batches = prepared.batches_in(run.clone());
    let batch = batches
        .next()
        .expect("a value that is no list is one batch")?;
    Ok(batch.into_iter().next().expect("one value"))
}

/// How long a followed log is waited for before whether to go on is looked at.
const WAIT: Duration = Duration::from_millis(100);

/// What following ends with where rows that were to come each after the last
/// do not.
const NOT_AT_THE_END: &str = "rows came before rows already given, as of a topic that got another \
     partition while followed, and the query needs where its list ends: run it again";

/// The rows that a change of a list brings, where its rows only come.
fn come(change: Change) -> Result<Vec<Value>> {
    Ok(match change {
        Change::Set(Held::List(rows)) => rows.values().map(Held::to_value).collect(),
        Change::List(list) => {
            let mut came = list
                .into_entries()
                .into_iter()
                .map(|(id, entry)| match entry {
                    Entry::Insert { place, value } => Ok((place.unwrap_or(id), value)),
                    _ => Err(Failure::wrong(NOT_AT_THE_END)),
                })
                .collect::<Result<Vec<(Key, Held)>>>()?;
            came.sort_by(|a, b| a.0.cmp(&b.0));
            came.into_iter()
                .map(|(_, value)| value.to_value())
                .collect()
        }
        other => panic!("rows that only come changed as {other:?}"),
    })
}

/// Calls `with` for the rows a followed query gives, as they come.
fn each_followed(
    following: &mut Following,
    with: &mut dyn FnMut(Vec<Value>) -> Result<()>,
) -> Result<()> {
    following.give_rows();
    loop {
        let moved = following.next(WAIT)?;
        if !moved.rows.is_empty() {
            with(moved.rows)?;
        }
        if let Some(change) = moved.change {
            with(come(change)?)?;
        }
        // Rows that only come are never taken back, so neither is an error.
        if let Some(error) = moved.error {
            return Err(error.into());
        }
        if moved.ended {
            return Ok(());
        }
    }
}

/// Where the rows that are printed come from.
pub enum From<'a> {
    Run(&'a Run),
    /// A followed query whose rows only come.
    Followed(&'a mut Following),
}

/// Calls `with` for each batch of the result.
fn each(
    prepared: &Prepared,
    from: From,
    mut with: impl FnMut(Vec<Value>) -> Result<()>,
) -> Result<()> {
    let run = match from {
        From::Run(run) => run,
        From::Followed(following) => return each_followed(following, &mut with),
    };
    if row_type(prepared.ty()).is_some() {
        for batch in prepared.batches_in(run.clone()) {
            with(batch?)?;
        }
        return Ok(());
    }
    with(vec![single(prepared, run)?])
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

fn json(prepared: &Prepared, paint: Paint, from: From, out: &mut dyn Write) -> Result<()> {
    let result = rows(prepared.ty());
    // A list that may be null has no rows for null, so JSON runs it whole.
    if let (From::Run(run), true) = (&from, !result.is_list || prepared.ty().optional) {
        let value = match result.is_list {
            true => prepared.run_in((*run).clone())?,
            false => single(prepared, run)?,
        };
        let result = prepared.ty();
        let mut text = String::new();
        render(&tree(result, &value), paint, 0, 0, 0, &mut text);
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
    each(prepared, from, |batch| {
        for row in batch {
            array.push(tree(result.ty, &row))?;
        }
        array.out.flush()?;
        Ok(())
    })?;
    array.finish()?;
    Ok(())
}

fn ndjson(prepared: &Prepared, from: From, out: &mut dyn Write) -> Result<()> {
    let result = rows(prepared.ty());
    each(prepared, from, |batch| {
        for row in batch {
            writeln!(out, "{}", to_json(result.ty, &row, Style::Compact))?;
        }
        out.flush()?;
        Ok(())
    })
}

/// Writes the rows that `change` brings to a list of `ty`, a line each.
pub fn came(out: &mut dyn Write, ty: &NqlType, change: &Change, raw: bool) -> Result<()> {
    let result = rows(ty);
    let mut line = |row: &Held| -> Result<()> {
        let row = row.to_value();
        let text = match raw {
            true => raw_value(result.ty, &row),
            false => to_json(result.ty, &row, Style::Compact),
        };
        writeln!(out, "{text}")?;
        Ok(())
    };
    match change {
        Change::Set(Held::List(all)) => all.values().try_for_each(&mut line)?,
        Change::List(list) => {
            for (_, entry) in list.entries() {
                if let Entry::Insert { value, .. } = entry {
                    line(value)?;
                }
            }
        }
        other => unreachable!("final rows only come: {other:?}"),
    }
    out.flush()?;
    Ok(())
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

fn raw(prepared: &Prepared, from: From, terminal: bool, out: &mut dyn Write) -> Result<()> {
    let shown = |text: String| match terminal {
        true => table::visible(&text),
        false => text,
    };
    let result = rows(prepared.ty());
    each(prepared, from, |batch| {
        for row in batch {
            match &row {
                // A list of its own, one element per line.
                Value::List(items) if !result.is_list => {
                    let item = match &result.ty.kind {
                        Kind::List(list) => (*list.item).clone(),
                        _ => dynamic_type(true),
                    };
                    for value in items {
                        writeln!(out, "{}", shown(raw_value(&item, value)))?;
                    }
                }
                value => writeln!(out, "{}", shown(raw_value(result.ty, value)))?,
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
    each(prepared, From::Run(run), |batch| {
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
        Failure::source(error.0)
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
    table::write(&mut out, &item, &all, result.is_list, paint, width, true)
        .expect("writing to memory");
    String::from_utf8_lossy(&out).into_owned()
}

/// The result as lines of `ndjson`, `raw` or a `table`, for a file too.
pub fn lines(
    prepared: &Prepared,
    format: Format,
    paint: Paint,
    run: &Run,
    width: Option<usize>,
    terminal: bool,
    out: &mut dyn Write,
) -> Result<()> {
    match format {
        Format::Json => json(prepared, paint, From::Run(run), out)?,
        Format::Ndjson => ndjson(prepared, From::Run(run), out)?,
        Format::Raw => raw(prepared, From::Run(run), terminal, out)?,
        // A table's cells cannot show rows that are lists.
        Format::Table if matches!(rows(prepared.ty()).ty.kind, Kind::List(_)) => {
            eprintln!("note: the rows are lists, which a table cannot show; this is JSON");
            json(prepared, paint, From::Run(run), out)?;
        }
        Format::Table => {
            let (ty, all, is_list) = collect(prepared, run)?;
            table::write(out, &ty, &all, is_list, paint, width, terminal)?;
        }
        Format::Csv | Format::Changes => unreachable!("their packages write"),
    }
    Ok(())
}

/// Whether the result is a list that is null, which the rows of a table or a
/// CSV file cannot show.
fn note_null(prepared: &Prepared, run: &Run) -> Result<()> {
    let ty = prepared.ty();
    let may_be_null = ty.optional && matches!(ty.kind, Kind::List(_));
    if may_be_null && prepared.run_in(run.clone())? == Value::Null {
        eprintln!("note: the result is null, so there are no rows");
    }
    Ok(())
}

/// Prints the rows of a followed query whose rows only come, as `ndjson`,
/// `raw` or `json`.
pub fn print_followed(
    prepared: &Prepared,
    following: &mut Following,
    format: Format,
    paint: Paint,
) -> Result<()> {
    let stdout = io::stdout();
    let terminal = stdout.is_terminal();
    let mut out = BufWriter::new(stdout.lock());
    let from = From::Followed(following);
    match format {
        Format::Json => json(prepared, paint, from, &mut out)?,
        Format::Raw => raw(prepared, from, terminal, &mut out)?,
        _ => ndjson(prepared, from, &mut out)?,
    }
    out.flush()?;
    Ok(())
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
    if format == Format::Changes {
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
    if matches!(format, Format::Table | Format::Csv) {
        note_null(prepared, run)?;
    }
    if format == Format::Csv {
        drop(out);
        return csv(session, prepared, run);
    }
    let width = terminal
        .then(terminal_size::terminal_size)
        .flatten()
        .map(|(width, _)| usize::from(width.0));
    lines(prepared, format, paint, run, width, terminal, &mut out)?;
    out.flush()?;
    Ok(())
}
