//! A log as a source: its value, or with `raw` its messages, and both followed.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use nql::change::Change;
use nql::package::prelude::*;
use nql::package::{Lines, Result, BATCH_ROWS};
use nql::types::value::Object;

use crate::message::{Line, TORN};
use crate::raw;
use crate::replay::{Cursor, Replay, Sniff, Step, SLICE};
use crate::{types, Target};

/// Where a log is read from.
enum Data {
    File(PathBuf),
    /// A pipe, read once: what follows its header.
    Stream(Mutex<Option<Lines>>),
}

struct LogFile {
    name: Arc<str>,
    data: Data,
    /// The first line, and the number of lines up to it.
    header: Vec<u8>,
    header_number: u64,
    /// The type of the logged value, and as the header writes it.
    ty: NqlType,
    written: String,
    raw: bool,
}

/// The header of a log, waiting for it on a pipe.
fn header(lines: &mut Lines, name: &str, pipe: bool) -> Result<(Vec<u8>, u64)> {
    let mut number = 0;
    loop {
        if let Some((_, text)) = lines.take()? {
            number += 1;
            if !text.is_empty() && text.last() != Some(&TORN) {
                return Ok((text.to_vec(), number));
            }
            continue;
        }
        // A file holds what it holds; a pipe may not have said it yet.
        if !pipe || lines.ended() {
            return Err(PackageError::new(format!("{name}: has no header")));
        }
        lines.wait(SLICE)?;
    }
}

pub(crate) fn open(target: Target, raw: bool, context: &Context) -> Result<Source> {
    let (name, mut lines, data) = match target {
        Target::Standard => {
            let name = "standard input";
            let lines = Lines::stream(name, || Ok(Box::new(std::io::stdin())));
            (name.to_string(), lines, None)
        }
        Target::File(path, name) => {
            let lines = Lines::file(&name, path.clone())?;
            (name, lines, Some(path))
        }
    };
    lines = lines.unpacked(Box::new(Sniff::default()));
    let (header, header_number) = header(&mut lines, &name, data.is_none())?;
    let Line::Header { ty: written, .. } = Line::parse(&header, &name, header_number)? else {
        return Err(PackageError::new(format!(
            "{name}: does not start with a header"
        )));
    };
    let ty = types::read(&written, context.parse_type)
        .map_err(|e| e.while_(format!("{name}: the type of its header")))?;
    let data = match data {
        Some(path) => Data::File(path),
        None => Data::Stream(Mutex::new(Some(lines))),
    };
    let source = match raw {
        true => raw::ty(&ty),
        false => ty.clone(),
    };
    let log = LogFile {
        name: name.into(),
        data,
        header,
        header_number,
        ty,
        written,
        raw,
    };
    Ok(Source::new(source, ChangesReader(Arc::new(log))))
}

impl LogFile {
    /// A cursor after the header.
    fn cursor(&self) -> Result<Cursor> {
        let lines = match &self.data {
            Data::File(path) => {
                let mut lines =
                    Lines::file(&self.name, path.clone())?.unpacked(Box::new(Sniff::default()));
                header(&mut lines, &self.name, false)?;
                lines
            }
            Data::Stream(lines) => {
                lines.lock().expect("a log's lines").take().ok_or_else(|| {
                    PackageError::new(format!("{}: can be read only once", self.name))
                })?
            }
        };
        let mut replay = Replay::new(self.name.clone(), self.ty.clone(), self.written.clone());
        replay.line(&self.header, self.header_number)?;
        Ok(Cursor::new(lines, replay, self.header_number))
    }

    fn is_stream(&self) -> bool {
        matches!(self.data, Data::Stream(_))
    }
}

struct ChangesReader(Arc<LogFile>);

impl ChangesReader {
    /// The value at the end of the log as it is, or of the pipe.
    fn value(&self, run: &Run) -> Result<Value> {
        let mut cursor = self.0.cursor()?;
        loop {
            while cursor.step()?.is_some() {
                if run.is_cancelled() {
                    return Err(PackageError::cancelled());
                }
            }
            if !self.0.is_stream() || cursor.lines.ended() {
                break;
            }
            if run.is_cancelled() {
                return Err(PackageError::cancelled());
            }
            cursor.lines.wait(SLICE)?;
        }
        match cursor.replay.value {
            Some(value) => Ok(value.to_value()),
            None if Replay::item(&self.0.ty).0 => Ok(Value::List(Vec::new())),
            None => Err(PackageError::new(format!(
                "{}: holds no value yet",
                self.0.name
            ))),
        }
    }

    /// The messages as rows, as they are read.
    fn raw_rows(&self, run: &Run) -> Result<Batches> {
        let log = self.0.clone();
        let mut commits = LogCommits::new(&log, None, run)?;
        let mut done = false;
        Ok(Batches::new(std::iter::from_fn(move || {
            let mut rows = Vec::new();
            while !done && rows.len() < BATCH_ROWS {
                // A pipe is waited for; a file ends where it ends.
                let wait = match log.is_stream() && rows.is_empty() {
                    true => SLICE,
                    false => Duration::ZERO,
                };
                let commit = match commits.next(wait) {
                    Ok(commit) => commit,
                    Err(error) => {
                        done = true;
                        return Some(Err(error));
                    }
                };
                let none = commit.changes.is_empty();
                for (_, change) in commit.changes {
                    if let TableChange::Append { rows: added, .. } = change {
                        rows.extend(added.into_iter().map(|(_, row)| row));
                    }
                }
                done = commit.ended || (!log.is_stream() && commit.caught_up && none);
                if none && !rows.is_empty() {
                    break;
                }
            }
            (!rows.is_empty()).then(|| Ok(Batch::of_rows(rows)))
        })))
    }
}

impl Reader for ChangesReader {
    fn read(&self, _keys: &[Key], _request: &Request, run: &Run) -> Result<Batches> {
        match self.0.raw {
            true => self.raw_rows(run),
            false => Ok(Batches::of_value(self.value(run)?)),
        }
    }

    fn feed(&self) -> Option<Feed> {
        Some(Feed {
            log: Arc::new(ChangesLog(self.0.clone())),
            table: self.0.name.to_string(),
            names: Names::Given,
            grows: self.0.raw,
            appends: false,
        })
    }

    fn describe(&self, _request: &Request) -> String {
        let raw = if self.0.raw { ", raw" } else { "" };
        format!("changes {}{raw}", self.0.name)
    }
}

struct ChangesLog(Arc<LogFile>);

impl Log for ChangesLog {
    fn open(&self, tables: &[Wanted], from: Option<&Value>, run: &Run) -> Result<Box<dyn Commits>> {
        if tables.len() != 1 {
            return Err(PackageError::new("a log of changes is one table"));
        }
        Ok(Box::new(LogCommits::new(&self.0, from, run)?))
    }

    fn describe(&self) -> String {
        format!("the changes of {}", self.0.name)
    }
}

enum State {
    /// Reading what there is, to give it as one value.
    First,
    /// Reading up to a position that was given.
    Resuming {
        stream: String,
        n: u64,
    },
    Following,
}

struct LogCommits {
    log: Arc<LogFile>,
    cursor: Cursor,
    state: State,
    run: Run,
}

/// `{stream, n}`: the last message taken in.
fn position(replay: &Replay) -> Option<Value> {
    if replay.read_stream.is_empty() {
        return None;
    }
    let n = i64::try_from(replay.n?).ok()?;
    let pairs = [
        ("stream", Value::Text(replay.read_stream.as_str().into())),
        ("n", Value::Int(n)),
    ];
    Some(Value::Object(Arc::new(Object::from_pairs(pairs))))
}

fn resume_at(position: &Value) -> Option<State> {
    let Value::Object(object) = position else {
        return None;
    };
    let (Some(Value::Text(stream)), Some(Value::Int(n))) = (object.get("stream"), object.get("n"))
    else {
        return None;
    };
    Some(State::Resuming {
        stream: stream.to_string(),
        n: u64::try_from(*n).ok()?,
    })
}

impl LogCommits {
    fn new(log: &Arc<LogFile>, from: Option<&Value>, run: &Run) -> Result<LogCommits> {
        let state = match from {
            Some(position) => resume_at(position).ok_or_else(|| {
                PackageError::new(format!("{}: not a position of a log", log.name))
            })?,
            // Raw rows are all given from the start; a value is one change.
            None if log.raw => State::Following,
            None => State::First,
        };
        Ok(LogCommits {
            log: log.clone(),
            cursor: log.cursor()?,
            state,
            run: run.clone(),
        })
    }

    fn commit(&mut self, step: &Step) -> Result<Commit> {
        // Read on, so as to say whether this was the last there is.
        let caught_up = !self.cursor.lines.ready()?;
        let replay = &self.cursor.replay;
        let changes = match self.log.raw {
            true => {
                let rows = raw::rows(replay, &self.log.ty, step);
                match rows.is_empty() {
                    true => Vec::new(),
                    false => vec![(0, TableChange::Append { part: 0, rows })],
                }
            }
            false => {
                let change = step.change.clone();
                change.map_or(Vec::new(), |c| vec![(0, TableChange::Change(c))])
            }
        };
        Ok(Commit {
            changes,
            position: position(replay),
            time: replay.time,
            caught_up,
            ended: self.cursor.lines.ended(),
        })
    }

    /// The position to resume from is not in the log.
    fn lost(&self, stream: &str, n: u64) -> PackageError {
        PackageError::new(format!(
            "{}: does not hold message n={n} of stream {stream}: the log was replaced or cut",
            self.log.name
        ))
    }
}

impl Commits for LogCommits {
    fn next(&mut self, wait: Duration) -> Result<Commit> {
        let until = Instant::now() + wait;
        loop {
            if self.run.is_cancelled() {
                return Err(PackageError::cancelled());
            }
            while let Some(step) = self.cursor.step()? {
                if self.run.is_cancelled() {
                    return Err(PackageError::cancelled());
                }
                let replay = &self.cursor.replay;
                match &self.state {
                    State::First => {}
                    State::Following => return self.commit(&step),
                    State::Resuming { stream, n } => {
                        let here = replay.n.expect("a message was taken");
                        if replay.read_stream == *stream {
                            if here > *n {
                                return Err(self.lost(stream, *n));
                            }
                            if here == *n {
                                self.state = State::Following;
                            }
                        }
                    }
                }
            }

            // All that is there has been taken in.
            let ended = self.cursor.lines.ended();
            match &self.state {
                State::First => {
                    if let Some(value) = &self.cursor.replay.value {
                        let change = TableChange::Change(Change::Set(value.clone()));
                        self.state = State::Following;
                        return Ok(Commit {
                            changes: vec![(0, change)],
                            position: position(&self.cursor.replay),
                            time: self.cursor.replay.time,
                            caught_up: true,
                            ended,
                        });
                    }
                }
                State::Resuming { stream, n } => {
                    if ended || !self.log.is_stream() {
                        return Err(self.lost(stream, *n));
                    }
                }
                State::Following => {}
            }
            let left = until.saturating_duration_since(Instant::now());
            if ended || left.is_zero() {
                let position = match self.state {
                    State::Following => position(&self.cursor.replay),
                    _ => None,
                };
                return Ok(Commit {
                    changes: Vec::new(),
                    position,
                    time: None,
                    caught_up: true,
                    ended,
                });
            }
            self.cursor.lines.wait(left.min(SLICE))?;
        }
    }
}
