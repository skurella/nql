//! Writing a log: a query's result, or a value kept current.
//!
//! One writer at a time: a lock on the file is held while writing. A value
//! that is kept is only ever appended to the log.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::{self, Read, Write};
use std::path::Path;

use nql::change::{Change, Held, Key, Rows};
use nql::package::prelude::*;
use nql::package::{Cause, Result};
use nql::types::time::Timestamp;

use crate::message::{
    header, merge, message, moved, no_positions, stream_id, After, Body, Line, PART_ROWS, TORN,
};
use crate::replay::{Replay, Sniff};
use crate::{encode, types, Target};

type Bytes = Box<dyn Write + Send>;

enum Sink {
    Plain(Bytes),
    Zstd(zstd::stream::write::Encoder<'static, Bytes>),
}

impl Sink {
    fn new(out: Bytes, compress: bool) -> io::Result<Sink> {
        Ok(match compress {
            true => Sink::Zstd(zstd::stream::write::Encoder::new(out, 0)?),
            false => Sink::Plain(out),
        })
    }

    /// Writes `line` and passes it on.
    fn line(&mut self, line: &str) -> io::Result<()> {
        let out: &mut dyn Write = match self {
            Sink::Plain(out) => out,
            Sink::Zstd(out) => out,
        };
        out.write_all(line.as_bytes())?;
        out.flush()
    }

    fn finish(self) -> io::Result<()> {
        match self {
            Sink::Plain(mut out) => out.flush(),
            Sink::Zstd(out) => out.finish()?.flush(),
        }
    }
}

fn name_of(target: &Target) -> &str {
    match target {
        Target::Standard => "standard output",
        Target::File(_, name) => name,
    }
}

fn failed(target: &Target) -> impl Fn(io::Error) -> PackageError + '_ {
    move |error| PackageError::new(format!("writing {}: {error}", name_of(target)))
}

/// The lines of the message `n` that sets the value, a large list in parts.
/// `more`: parts of it are still to be written after these.
pub(crate) fn set_lines(
    n: u64,
    moved: Option<&Value>,
    time: Option<Timestamp>,
    ty: &NqlType,
    value: &Held,
    more: bool,
    mut put: impl FnMut(String) -> Result<()>,
) -> Result<()> {
    // The positions and the time come with the last part.
    let line = |part: &Held, more: bool| {
        let (at, time) = if more { (None, None) } else { (moved, time) };
        message(n, at, time, |out| {
            out.push_str(",\"set\":");
            encode::held(out, ty, part);
            if more {
                out.push_str(",\"more\":true");
            }
        })
    };
    let Held::List(rows) = value else {
        return put(line(value, more));
    };
    if rows.len() <= PART_ROWS {
        return put(line(value, more));
    }
    let mut all = rows.iter().peekable();
    while all.peek().is_some() {
        let part = all.by_ref().take(PART_ROWS);
        let part = Rows::from_keyed(part.map(|(id, place, value)| (id, place, value.clone())));
        let last = all.peek().is_none();
        put(line(&Held::List(part), more || !last))?;
    }
    Ok(())
}

/// A query's result written as a log of one value.
pub(crate) struct LogWriter {
    target: Target,
    compress: bool,
    out: Option<Sink>,
    file: Option<AtomicFile>,
    /// The lock on a log that is replaced, so that none is writing it.
    lock: Option<File>,
    ty: Option<NqlType>,
    /// Rows not yet written: a part is written once another follows it.
    pending: Vec<Value>,
    rows: u64,
}

impl LogWriter {
    pub fn new(target: Target, compress: bool) -> LogWriter {
        LogWriter {
            target,
            compress,
            out: None,
            file: None,
            lock: None,
            ty: None,
            pending: Vec::new(),
            rows: 0,
        }
    }

    /// Writes the first `count` of the pending rows as a part.
    fn part(&mut self, count: usize, more: bool) -> Result<()> {
        let ty = self.ty.as_ref().expect("begin was called");
        let first = self.rows as usize;
        let rows = self.pending.drain(..count);
        let (is_list, item) = Replay::item(ty);
        let value = match is_list {
            true => {
                let rows = rows.enumerate().map(|(index, value)| {
                    let id = Key::index(first + index);
                    (id.clone(), id, Held::new(value, item))
                });
                Held::List(Rows::from_keyed(rows))
            }
            false => {
                let value = rows.into_iter().next().expect("the value");
                Held::new(value, ty)
            }
        };
        self.rows += count as u64;
        let out = self.out.as_mut().expect("begin was called");
        let fail = failed(&self.target);
        set_lines(0, None, None, ty, &value, more, |line| {
            out.line(&line).map_err(&fail)
        })
    }
}

impl Writer for LogWriter {
    fn begin(&mut self, ty: &NqlType) -> Result<()> {
        let bytes: Bytes = match &self.target {
            Target::Standard => Box::new(io::stdout()),
            Target::File(path, name) => {
                if path.is_file() {
                    self.lock = Some(locked(path, name)?);
                }
                let (atomic, file) = AtomicFile::create(path).map_err(failed(&self.target))?;
                self.file = Some(atomic);
                Box::new(file)
            }
        };
        let mut out = Sink::new(bytes, self.compress).map_err(failed(&self.target))?;
        out.line(&header(&stream_id(), &types::write(ty), None))
            .map_err(failed(&self.target))?;
        self.out = Some(out);
        self.ty = Some(ty.clone());
        Ok(())
    }

    fn write(&mut self, rows: Vec<Value>) -> Result<()> {
        self.pending.extend(rows);
        while self.pending.len() > PART_ROWS {
            self.part(PART_ROWS, true)?;
        }
        Ok(())
    }

    fn finish(&mut self) -> Result<Written> {
        self.part(self.pending.len(), false)?;
        let out = self.out.take().expect("begin was called");
        out.finish().map_err(failed(&self.target))?;
        if let Some(file) = self.file.take() {
            file.commit().map_err(failed(&self.target))?;
        }
        self.lock = None;
        Ok(Written {
            rows: self.rows,
            to: match &self.target {
                Target::Standard => None,
                Target::File(_, name) => Some(name.clone()),
            },
        })
    }

    fn abort(&mut self) {
        self.out = None;
        self.file = None;
        self.lock = None;
    }
}

/// The file at `path`, made if it is not there, opened to be read and appended
/// to, and locked against other writers until it is closed.
fn locked(path: &Path, name: &str) -> Result<File> {
    let fail = |e: io::Error| PackageError::new(format!("{name}: {e}"));
    loop {
        let file = OpenOptions::new()
            .read(true)
            .append(true)
            .create(true)
            .open(path)
            .map_err(fail)?;
        match file.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => {
                return Err(PackageError::new(format!(
                    "{name}: another writer is writing this log"
                ))
                .because(Cause::Refused))
            }
            Err(TryLockError::Error(e)) => return Err(fail(e)),
        }
        // Replaced between the open and the lock: the new one is to be locked.
        if same_file(&file, path).map_err(fail)? {
            return Ok(file);
        }
    }
}

fn same_file(file: &File, path: &Path) -> io::Result<bool> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let (open, there) = (file.metadata()?, std::fs::metadata(path)?);
        Ok((open.dev(), open.ino()) == (there.dev(), there.ino()))
    }
    #[cfg(not(unix))]
    {
        let _ = (file, path);
        Ok(true)
    }
}

/// What a log that is there holds, up to its last whole message.
struct Found {
    ty: String,
    /// The writer's run whose header was last.
    stream: String,
    /// The number of the last message.
    last: Option<u64>,
    at: Value,
    has_value: bool,
    /// Its text ends in a line that was never finished.
    torn: bool,
}

/// Reads the whole lines of `text` as a reader does. An error where it is not a
/// log: then it is not to be written to.
fn scan(text: &[u8], name: &str) -> Result<Found> {
    let mut found = Found {
        ty: String::new(),
        stream: String::new(),
        last: None,
        at: no_positions(),
        has_value: false,
        torn: !text.is_empty() && !text.ends_with(b"\n"),
    };
    let mut lines = text.split(|b| *b == b'\n');
    // What follows the last new line is no line.
    lines.next_back();
    for (number, line) in (1..).zip(lines) {
        if line.is_empty() || line.last() == Some(&TORN) {
            continue;
        }
        match Line::parse(line, name, number)? {
            Line::Header { stream, ty, after } => {
                (found.stream, found.ty) = (stream, ty);
                match after {
                    Some(after) => found.last = Some(after.n),
                    None => {
                        (found.last, found.at, found.has_value) = (None, no_positions(), false);
                    }
                }
            }
            Line::Message { n, moved, body, .. } => {
                if matches!(body, Body::Set { more: true, .. }) {
                    continue;
                }
                if let Some(moved) = moved {
                    found.at = merge(&found.at, &moved)?;
                }
                found.has_value |= matches!(body, Body::Set { .. });
                found.last = Some(n);
            }
        }
    }
    // A header that was never finished may be written after; nothing else.
    let start = &text[..text.len().min(7)];
    if found.ty.is_empty() && !b"{\"nql\":".starts_with(start) {
        return Err(PackageError::new(format!(
            "{name}: is not a log of changes"
        )));
    }
    Ok(found)
}

/// The first bytes of a zstd frame.
const MAGIC: [u8; 4] = [0x28, 0xb5, 0x2f, 0xfd];

/// How packed bytes end.
#[derive(Debug, PartialEq)]
enum End {
    /// After a frame.
    Whole,
    /// In a frame, after a block: an empty last block ends it.
    Open,
    /// In a block or in a frame's header.
    Cut,
}

/// How the zstd frames of `packed` end, told by the sizes they give.
fn end_of(mut packed: &[u8]) -> End {
    while !packed.is_empty() {
        let [a, b, c, d, descriptor, rest @ ..] = packed else {
            return End::Cut;
        };
        if [*a, *b, *c, *d] != MAGIC {
            return End::Cut;
        }
        // The window, the dictionary's id and the content's size.
        let single = descriptor & 0x20 != 0;
        let dictionary = [0, 1, 2, 4][usize::from(descriptor & 3)];
        let size = [usize::from(single), 2, 4, 8][usize::from(descriptor >> 6)];
        let Some(mut rest) = rest.get(usize::from(!single) + dictionary + size..) else {
            return End::Cut;
        };
        loop {
            if rest.is_empty() {
                return End::Open;
            }
            let [a, b, c, after @ ..] = rest else {
                return End::Cut;
            };
            let block = u32::from_le_bytes([*a, *b, *c, 0]);
            // A block of one repeated byte holds it once.
            let length = match (block >> 1) & 3 {
                1 => 1,
                _ => (block >> 3) as usize,
            };
            let Some(next) = after.get(length..) else {
                return End::Cut;
            };
            rest = next;
            if block & 1 != 0 {
                break;
            }
        }
        let checksum = if descriptor & 4 != 0 { 4 } else { 0 };
        let Some(next) = rest.get(checksum..) else {
            return End::Cut;
        };
        packed = next;
    }
    End::Whole
}

/// A value kept as a log that is appended to.
pub(crate) struct LogReplica {
    target: Target,
    compress: bool,
    sync: bool,
    out: Option<Sink>,
    /// The file, locked while it is written; None for a pipe.
    lock: Option<File>,
    ty: Option<NqlType>,
    next: u64,
    at: Value,
    /// The time of the next message.
    time: Option<Timestamp>,
    has_value: bool,
    /// The file's length after what was last written.
    length: u64,
    messages: u64,
}

impl LogReplica {
    pub fn new(target: Target, compress: bool, sync: bool) -> LogReplica {
        LogReplica {
            target,
            compress,
            sync,
            out: None,
            lock: None,
            ty: None,
            next: 0,
            at: no_positions(),
            time: None,
            has_value: false,
            length: 0,
            messages: 0,
        }
    }

    /// Locks the log at `path` and reads it, then writes the header that goes
    /// on from it, or starts it.
    fn open(&mut self, path: &Path, name: &str, ty: &str) -> Result<Sink> {
        let fail = |e: io::Error| PackageError::new(format!("{name}: {e}"));
        let mut file = locked(path, name)?;
        let mut packed = Vec::new();
        file.read_to_end(&mut packed).map_err(fail)?;

        // Its text, unpacked as far as it goes.
        let compressed = match packed.is_empty() {
            true => self.compress,
            false => packed.starts_with(&MAGIC),
        };
        let mut text = Vec::new();
        if compressed && !packed.is_empty() {
            let mut decoder = zstd::stream::read::Decoder::new(&packed[..]).map_err(fail)?;
            // What a cut frame gave before its end is kept.
            let _ = decoder.read_to_end(&mut text);
        } else {
            nql::package::Unpack::unpack(&mut Sniff::default(), &packed, &mut text)
                .map_err(fail)?;
        }
        let found = scan(&text, name)?;
        if !found.ty.is_empty() && found.ty != ty {
            return Err(PackageError::new(format!(
                "{name}: is a log of {}, not of {ty}",
                found.ty
            )));
        }

        // A frame that was not ended is ended, so that another can follow.
        if compressed {
            match end_of(&packed) {
                End::Whole => {}
                End::Open => file.write_all(&[1, 0, 0]).map_err(fail)?,
                // Cut within a block, it cannot be: written anew, and followers
                // are told that the file was replaced.
                End::Cut => {
                    let (atomic, new) = AtomicFile::create(path).map_err(fail)?;
                    zstd::stream::copy_encode(&text[..], new, 0).map_err(fail)?;
                    atomic.commit().map_err(fail)?;
                    file = locked(path, name)?;
                }
            }
        }

        let bytes = Box::new(file.try_clone().map_err(fail)?);
        let mut out = Sink::new(bytes, compressed).map_err(fail)?;
        if found.torn {
            out.line(&format!("{}\n", TORN as char)).map_err(fail)?;
        }
        let after = found.last.map(|n| After {
            stream: found.stream.clone(),
            n,
        });
        out.line(&header(&stream_id(), ty, after.as_ref()))
            .map_err(fail)?;
        self.next = found.last.map_or(0, |n| n + 1);
        (self.at, self.has_value) = (found.at, found.has_value);
        self.length = file.metadata().map_err(fail)?.len();
        self.lock = Some(file);
        Ok(out)
    }

    /// An error where the file is not as this writer left it: something that
    /// takes no lock has written to it.
    fn alone(&self) -> Result<()> {
        let (Target::File(path, name), Some(file)) = (&self.target, &self.lock) else {
            return Ok(());
        };
        let length = std::fs::metadata(path).map(|m| m.len()).ok();
        let same = same_file(file, path).unwrap_or(false);
        if length != Some(self.length) || !same {
            return Err(
                PackageError::new(format!("{name}: another writer has changed the log"))
                    .because(Cause::Refused),
            );
        }
        Ok(())
    }

    /// What of `at` moved since the last message.
    fn moved(&self, at: &Positions) -> Result<Option<Value>> {
        match at {
            Value::Object(_) => Ok(moved(&self.at, at)),
            other => Err(PackageError::new(format!(
                "positions are an object, not {other:?}"
            ))),
        }
    }

    /// Writes what `lines` gives as one message.
    fn send(&mut self, lines: impl FnOnce(&mut Sink, &Target) -> Result<()>) -> Result<()> {
        self.alone()?;
        let out = self.out.as_mut().expect("begin was called");
        lines(out, &self.target)?;
        if let Some(file) = &self.lock {
            let fail = failed(&self.target);
            if self.sync {
                file.sync_data().map_err(&fail)?;
            }
            self.length = file.metadata().map_err(&fail)?.len();
        }
        self.next += 1;
        self.messages += 1;
        Ok(())
    }
}

impl Replica for LogReplica {
    fn holds_positions(&self, _shape: &Shape) -> bool {
        // A pipe or a device holds no log to go on from.
        matches!(&self.target, Target::File(path, _) if !path.exists() || path.is_file())
    }

    fn begin(&mut self, shape: &Shape) -> Result<Option<Positions>> {
        let ty = types::write(&shape.ty);
        self.ty = Some(shape.ty.clone());
        let out = match &self.target {
            // A pipe or a device holds no log to go on from.
            Target::File(path, name) if !path.exists() || path.is_file() => {
                let (path, name) = (path.clone(), name.clone());
                self.open(&path, &name, &ty)?
            }
            target => {
                let bytes: Bytes = match target {
                    Target::Standard => Box::new(io::stdout()),
                    Target::File(path, _) => {
                        let file = OpenOptions::new().write(true).open(path);
                        Box::new(file.map_err(failed(target))?)
                    }
                };
                let mut out = Sink::new(bytes, self.compress).map_err(failed(target))?;
                out.line(&header(&stream_id(), &ty, None))
                    .map_err(failed(target))?;
                out
            }
        };
        self.out = Some(out);
        let known = self.has_value && self.at != no_positions();
        Ok(known.then(|| self.at.clone()))
    }

    fn at_time(&mut self, time: Option<Timestamp>) {
        self.time = time;
    }

    fn reset(&mut self, value: &Held, at: &Positions) -> Result<()> {
        let ty = self.ty.clone().expect("begin was called");
        let (n, moved, time) = (self.next, self.moved(at)?, self.time.take());
        self.send(|out, target| {
            set_lines(n, moved.as_ref(), time, &ty, value, false, |line| {
                out.line(&line).map_err(failed(target))
            })
        })?;
        (self.at, self.has_value) = (at.clone(), true);
        Ok(())
    }

    fn apply(&mut self, change: Option<&Change>, at: &Positions) -> Result<()> {
        let (moved, time) = (self.moved(at)?, self.time.take());
        if change.is_none() && moved.is_none() {
            return Ok(());
        }
        if change.is_some() && !self.has_value {
            return Err(PackageError::new("a change before the value"));
        }
        let ty = self.ty.clone().expect("begin was called");
        let line = message(self.next, moved.as_ref(), time, |out| {
            if let Some(change) = change {
                out.push_str(",\"change\":");
                encode::change(out, &ty, change);
            }
        });
        self.send(|out, target| out.line(&line).map_err(failed(target)))?;
        self.at = at.clone();
        Ok(())
    }

    fn finish(&mut self) -> Result<Written> {
        if let Some(out) = self.out.take() {
            out.finish().map_err(failed(&self.target))?;
        }
        self.lock = None;
        Ok(Written {
            rows: self.messages,
            to: match &self.target {
                Target::Standard => None,
                Target::File(_, name) => Some(name.clone()),
            },
        })
    }
}
