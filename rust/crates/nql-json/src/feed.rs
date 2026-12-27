//! A file of one value per line, followed: each line is a row, named by the
//! byte it starts at, and rows only ever come.

use std::fs::File;
use std::io::{self, Read};
use std::sync::Arc;
use std::time::{Duration, Instant};

use nql::package::prelude::*;
use nql::package::{Lines, Result};

use crate::input::{whole_text, Input, Next};
use crate::parse::{Fit, Keys};

/// How long a wait goes on before the run is asked whether it is cancelled.
const SLICE: Duration = Duration::from_millis(50);

pub(crate) struct LineLog {
    pub input: Input,
    pub row: NqlType,
    pub fit: Fit,
}

/// The feed of the lines of `input`; None for a gzip file, whose lines have no
/// places to go on from.
pub(crate) fn feed(input: &Input, row: &NqlType, fit: Fit) -> Option<Feed> {
    if input.path().is_some_and(is_gzip) {
        return None;
    }
    Some(Feed {
        log: Arc::new(LineLog {
            input: input.clone(),
            row: row.clone(),
            fit,
        }),
        table: input.name.to_string(),
        names: Names::Given,
        grows: true,
        appends: false,
    })
}

fn is_gzip(path: &std::path::Path) -> bool {
    // Looking into a pipe would wait for it, and take what it gives.
    if !std::fs::metadata(path).is_ok_and(|m| m.is_file()) {
        return false;
    }
    let mut magic = [0; 2];
    let read = File::open(path).and_then(|mut file| file.read_exact(&mut magic));
    read.is_ok() && magic == [0x1f, 0x8b]
}

/// The new lines of the file before `end`, to say the line of an error.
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

impl Log for LineLog {
    fn open(&self, tables: &[Wanted], from: Option<&Value>, run: &Run) -> Result<Box<dyn Commits>> {
        if tables.len() != 1 {
            return Err(PackageError::new("a file of lines is one table"));
        }
        let name = self.input.name.clone();
        let mut line = 0;
        let mut lines = match self.input.path() {
            Some(path) => Lines::file(&name, path.to_path_buf())?,
            None => {
                let input = self.input.clone();
                Lines::stream(&name, move || match input.read() {
                    Ok(bytes) => Ok(Box::new(bytes)),
                    Err(error) => Err(io::Error::other(error.0.to_string())),
                })
            }
        };
        if let Some(position) = from {
            lines.resume(position)?;
            let path = self.input.path().expect("a stream has no positions");
            line = lines_before(path, lines.offset())?;
        }
        Ok(Box::new(LineCommits {
            name,
            lines,
            line,
            row: self.row.clone(),
            fit: self.fit,
            keys: Keys::default(),
            run: run.clone(),
        }))
    }

    fn behind(&self, _tables: &[Wanted], from: &Value) -> Result<Option<String>> {
        let (Some(path), Some(at)) = (self.input.path(), Lines::byte_of(from)) else {
            return Ok(None);
        };
        let length = std::fs::metadata(path)
            .map_err(|e| PackageError::new(format!("{}: {e}", self.input.name)))?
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
        format!("the lines of {}", self.input.name)
    }
}

/// The most rows of a commit. A view takes a commit in one step, and a step of
/// more rows costs more a row and holds more at once.
const COMMIT_ROWS: usize = 1024;

struct LineCommits {
    name: Arc<str>,
    lines: Lines,
    /// The lines taken so far.
    line: u64,
    row: NqlType,
    fit: Fit,
    keys: Keys,
    run: Run,
}

impl LineCommits {
    /// The rows of the lines at hand, at most a batch of them.
    fn rows(&mut self) -> Result<Vec<(Id, Value)>> {
        let mut rows = Vec::new();
        while rows.len() < COMMIT_ROWS {
            let Some((offset, mut text)) = self.lines.take()? else {
                break;
            };
            self.line += 1;
            if offset == 0 {
                text = text.strip_prefix(b"\xef\xbb\xbf").unwrap_or(text);
            }
            while let [rest @ .., b'\r'] = text {
                text = rest;
            }
            if text.iter().all(|b| matches!(b, b' ' | b'\t' | b'\r')) {
                continue;
            }
            let (row, fit) = (&self.row, self.fit);
            let found = whole_text(&self.name, (self.line, 0), text, &mut self.keys, |parser| {
                parser.typed(row, fit)
            })?;
            let offset = i64::try_from(offset).expect("a file's offset");
            if let Next::Row(value) = found {
                rows.push((Id::of_value(&Value::Int(offset)), value));
            }
        }
        Ok(rows)
    }
}

impl Commits for LineCommits {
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
            let caught_up = rows.len() < COMMIT_ROWS;
            let changes = match rows.is_empty() {
                true => Vec::new(),
                false => vec![(0, TableChange::Append { part: 0, rows })],
            };
            return Ok(Commit {
                changes,
                position: Some(self.lines.mark()),
                time: None,
                caught_up,
                ended,
            });
        }
    }
}
