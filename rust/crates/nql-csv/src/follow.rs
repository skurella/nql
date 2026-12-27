//! A CSV file followed: each record is a row, named by the byte it starts at,
//! and rows only ever come. A record is whole once its last line has ended.

use std::fs::File;
use std::io::{self, Read};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use nql::package::prelude::*;
use nql::package::{Lines, Result, BATCH_ROWS};

use crate::read::{row, Shape};

/// How long a wait goes on before the run is asked whether it is cancelled.
const SLICE: Duration = Duration::from_millis(50);

#[derive(Clone)]
pub(crate) struct RecordLog {
    pub path: PathBuf,
    pub shape: Shape,
}

pub(crate) fn feed(log: RecordLog) -> Feed {
    Feed {
        table: log.shape.name.to_string(),
        names: Names::Given,
        grows: true,
        appends: true,
        log: Arc::new(log),
    }
}

/// Whether a quoted field is still open after `line`, `open` before it: a
/// quote opens a field only where the field starts, and two within stand for
/// one.
fn quoted(line: &[u8], delimiter: u8, mut open: bool) -> bool {
    let mut at_start = !open;
    let mut bytes = line.iter().peekable();
    while let Some(&byte) = bytes.next() {
        if open && byte == b'"' {
            open = bytes.next_if_eq(&&b'"').is_some();
        } else if at_start && byte == b'"' {
            open = true;
        }
        at_start = !open && byte == delimiter;
    }
    open
}

/// The new lines of the file before byte `end`.
fn lines_before(path: &std::path::Path, end: u64) -> io::Result<u64> {
    let mut input = File::open(path)?.take(end);
    let mut chunk = vec![0; 1 << 16];
    let mut lines = 0;
    loop {
        match input.read(&mut chunk)? {
            0 => return Ok(lines),
            n => lines += chunk[..n].iter().filter(|b| **b == b'\n').count() as u64,
        }
    }
}

impl Log for RecordLog {
    fn open(&self, tables: &[Wanted], from: Option<&Value>, run: &Run) -> Result<Box<dyn Commits>> {
        if tables.len() != 1 {
            return Err(PackageError::new("a CSV file is one table"));
        }
        let mut lines = Lines::file(&self.shape.name, self.path.clone())?;
        let mut line = 0;
        if let Some(position) = from {
            lines.resume(position)?;
            // The lines before, so that a record is named by its line.
            let byte = Lines::byte_of(position).unwrap_or_default();
            line = lines_before(&self.path, byte)
                .map_err(|e| PackageError::new(format!("{}: {e}", self.shape.name)))?;
        }
        Ok(Box::new(Records {
            header: self.shape.header && from.is_none(),
            position: lines.mark(),
            shape: self.shape.clone(),
            lines,
            record: Vec::new(),
            start: 0,
            line,
            first_line: 0,
            open: false,
            run: run.clone(),
        }))
    }

    fn behind(&self, _tables: &[Wanted], from: &Value) -> Result<Option<String>> {
        let Some(at) = Lines::byte_of(from) else {
            return Ok(None);
        };
        let length = std::fs::metadata(&self.path)
            .map_err(|e| PackageError::new(format!("{}: {e}", self.shape.name)))?
            .len();
        match length.checked_sub(at) {
            Some(bytes) => Ok(Some(format!("{bytes} bytes"))),
            None => Err(PackageError::new(
                "the file is shorter than what was read: nq run --rebuild starts it over",
            )),
        }
    }

    fn shown(&self, from: &Value) -> Value {
        match Lines::byte_of(from) {
            Some(byte) => Value::Int(byte as i64),
            None => from.clone(),
        }
    }

    fn describe(&self) -> String {
        format!("the records of {}", self.shape.name)
    }
}

struct Records {
    shape: Shape,
    lines: Lines,
    /// The header is still to come.
    header: bool,
    /// The lines of a record that has not ended, and where it starts.
    record: Vec<u8>,
    start: u64,
    /// The lines taken, and the one the record starts on.
    line: u64,
    first_line: u64,
    open: bool,
    /// After the last whole record.
    position: Value,
    run: Run,
}

impl Records {
    /// The rows of the records at hand, at most a batch of them.
    fn rows(&mut self) -> Result<Vec<(Id, Value)>> {
        let mut rows = Vec::new();
        while rows.len() < BATCH_ROWS {
            let Some((offset, mut text)) = self.lines.take()? else {
                break;
            };
            self.line += 1;
            if offset == 0 {
                text = text.strip_prefix(b"\xef\xbb\xbf").unwrap_or(text);
            }
            if self.record.is_empty() {
                (self.start, self.first_line) = (offset, self.line);
            } else {
                self.record.push(b'\n');
            }
            self.record.extend_from_slice(text);
            self.open = quoted(text, self.shape.delimiter, self.open);
            if self.open {
                continue;
            }
            let record = std::mem::take(&mut self.record);
            self.position = self.lines.mark();
            if record.iter().all(|b| *b == b'\r') {
                continue;
            }
            if std::mem::take(&mut self.header) {
                continue;
            }
            let id = i64::try_from(self.start).expect("a file's offset");
            let value = row(&self.shape, self.first_line, &record)?;
            rows.push((Id::of_value(&Value::Int(id)), value));
        }
        Ok(rows)
    }
}

impl Commits for Records {
    fn next(&mut self, wait: Duration) -> Result<Commit> {
        let until = Instant::now() + wait;
        loop {
            if self.run.is_cancelled() {
                return Err(PackageError::cancelled());
            }
            let rows = self.rows()?;
            let left = until.saturating_duration_since(Instant::now());
            let ended = self.lines.ended();
            if rows.is_empty() && !ended && !left.is_zero() {
                self.lines.wait(left.min(SLICE))?;
                continue;
            }
            let caught_up = rows.len() < BATCH_ROWS;
            let changes = match rows.is_empty() {
                true => Vec::new(),
                false => vec![(0, TableChange::Append { part: 0, rows })],
            };
            return Ok(Commit {
                changes,
                position: Some(self.position.clone()),
                caught_up,
                ended,
                time: None,
            });
        }
    }
}
