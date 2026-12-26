//! Writing a log: a query's result, or a value kept current.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use nql::change::{Change, Held, Key, Rows};
use nql::package::prelude::*;
use nql::package::Result;

use crate::message::{header, message, moved, no_positions, stream_id, Body, Line, PART_ROWS};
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
    ty: &NqlType,
    value: &Held,
    more: bool,
    mut put: impl FnMut(String) -> Result<()>,
) -> Result<()> {
    let line = |part: &Held, at: Option<&Value>, more: bool| {
        message(n, at, |out| {
            out.push_str(",\"set\":");
            encode::held(out, ty, part);
            if more {
                out.push_str(",\"more\":true");
            }
        })
    };
    let Held::List(rows) = value else {
        return put(line(value, moved, more));
    };
    if rows.len() <= PART_ROWS {
        return put(line(value, moved, more));
    }
    let mut all = rows.iter().peekable();
    while all.peek().is_some() {
        let part = all.by_ref().take(PART_ROWS);
        let part = Rows::from_keyed(part.map(|(id, place, value)| (id, place, value.clone())));
        let last = all.peek().is_none();
        // The positions come with the last part.
        let at = moved.filter(|_| last);
        put(line(&Held::List(part), at, more || !last))?;
    }
    Ok(())
}

/// A query's result written as a log of one value.
pub(crate) struct LogWriter {
    target: Target,
    compress: bool,
    out: Option<Sink>,
    file: Option<AtomicFile>,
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
        set_lines(0, None, ty, &value, more, |line| {
            out.line(&line).map_err(&fail)
        })
    }
}

impl Writer for LogWriter {
    fn begin(&mut self, ty: &NqlType) -> Result<()> {
        let bytes: Bytes = match &self.target {
            Target::Standard => Box::new(io::stdout()),
            Target::File(path, _) => {
                let (atomic, file) = AtomicFile::create(path).map_err(failed(&self.target))?;
                self.file = Some(atomic);
                Box::new(file)
            }
        };
        let mut out = Sink::new(bytes, self.compress).map_err(failed(&self.target))?;
        out.line(&header(&stream_id(), &types::write(ty)))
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
    }
}

/// What a log that is there holds, up to its last whole message.
struct Found {
    stream: String,
    ty: String,
    /// The number of the next message.
    next: u64,
    at: Value,
    has_value: bool,
    compressed: bool,
    /// Its bytes unpacked up to there.
    whole: Vec<u8>,
    /// Something after them is to be cut off.
    torn: bool,
}

fn scan(path: &Path, name: &str) -> Result<Option<Found>> {
    let fail = |e: io::Error| PackageError::new(format!("{name}: {e}"));
    let mut packed = Vec::new();
    match File::open(path) {
        Ok(mut file) => file.read_to_end(&mut packed).map_err(fail)?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(fail(e)),
    };

    // Unpacked, as far as it goes.
    let compressed = packed.starts_with(&[0x28, 0xb5, 0x2f, 0xfd]);
    let (mut bytes, mut torn) = (Vec::new(), false);
    if compressed {
        let mut decoder = zstd::stream::read::Decoder::new(&packed[..]).map_err(fail)?;
        torn = decoder.read_to_end(&mut bytes).is_err();
    } else {
        nql::package::Unpack::unpack(&mut Sniff::default(), &packed, &mut bytes).map_err(fail)?;
    }

    let mut found = Found {
        stream: String::new(),
        ty: String::new(),
        next: 0,
        at: no_positions(),
        has_value: false,
        compressed,
        whole: Vec::new(),
        torn,
    };
    let (mut end, mut from, mut number) = (0, 0, 0);
    while let Some(length) = bytes[from..].iter().position(|b| *b == b'\n') {
        let text = &bytes[from..from + length];
        from += length + 1;
        number += 1;
        if text.is_empty() {
            continue;
        }
        match Line::parse(text, name, number)? {
            Line::Header { stream, ty } => {
                (found.stream, found.ty) = (stream, ty);
                (found.next, found.at, found.has_value) = (0, no_positions(), false);
                end = from;
            }
            Line::Message { n, moved, body } => {
                if matches!(body, Body::Set { more: true, .. }) {
                    continue;
                }
                if let Some(moved) = moved {
                    found.at = crate::message::merge(&found.at, &moved)?;
                }
                found.has_value |= matches!(body, Body::Set { .. });
                found.next = n + 1;
                end = from;
            }
        }
    }
    // Only a torn header is written over; anything else is not this format's.
    let start = &bytes[..bytes.len().min(7)];
    if end == 0 && !b"{\"nql\":".starts_with(start) {
        return Err(PackageError::new(format!(
            "{name}: is not a log of changes"
        )));
    }
    found.torn |= end < bytes.len();
    bytes.truncate(end);
    found.whole = bytes;
    Ok((end > 0).then_some(found))
}

/// A value kept as a log that is appended to.
pub(crate) struct LogReplica {
    target: Target,
    compress: bool,
    sync: bool,
    out: Option<Sink>,
    ty: Option<NqlType>,
    next: u64,
    at: Value,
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
            ty: None,
            next: 0,
            at: no_positions(),
            has_value: false,
            length: 0,
            messages: 0,
        }
    }

    /// Makes the file at `path` end at its last whole message, and opens it to
    /// be appended to.
    fn reopen(&mut self, path: &PathBuf, found: &Found) -> io::Result<Bytes> {
        if found.torn && found.compressed {
            // A frame that was not ended cannot be appended after: written anew.
            let (atomic, file) = AtomicFile::create(path)?;
            zstd::stream::copy_encode(&found.whole[..], file, 0)?;
            atomic.commit()?;
        }
        let file = OpenOptions::new().append(true).open(path)?;
        if found.torn && !found.compressed {
            file.set_len(found.whole.len() as u64)?;
        }
        Ok(Box::new(file))
    }

    /// An error where the file is not as this writer left it.
    fn alone(&self) -> Result<()> {
        let Target::File(path, name) = &self.target else {
            return Ok(());
        };
        let length = std::fs::metadata(path).map(|m| m.len()).ok();
        if length != Some(self.length) {
            return Err(PackageError::new(format!(
                "{name}: another writer has changed the log"
            )));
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
        if let Target::File(path, _) = &self.target {
            let fail = failed(&self.target);
            if self.sync {
                File::open(path)
                    .and_then(|f| f.sync_data())
                    .map_err(&fail)?;
            }
            self.length = std::fs::metadata(path).map_err(&fail)?.len();
        }
        self.next += 1;
        self.messages += 1;
        Ok(())
    }
}

impl Replica for LogReplica {
    fn begin(&mut self, shape: &Shape) -> Result<Option<Positions>> {
        let ty = types::write(&shape.ty);
        self.ty = Some(shape.ty.clone());
        let found = match &self.target {
            Target::Standard => None,
            Target::File(path, name) => scan(path, name)?,
        };
        let mut compress = self.compress;
        let bytes: Bytes = match &self.target {
            Target::Standard => Box::new(io::stdout()),
            Target::File(path, name) => match &found {
                Some(found) => {
                    if found.ty != ty {
                        return Err(PackageError::new(format!(
                            "{name}: is a log of {}, not of {ty}",
                            found.ty
                        )));
                    }
                    compress = found.compressed;
                    let path = path.clone();
                    self.reopen(&path, found).map_err(failed(&self.target))?
                }
                None => Box::new(File::create(path).map_err(failed(&self.target))?),
            },
        };
        let mut out = Sink::new(bytes, compress).map_err(failed(&self.target))?;
        match &found {
            Some(found) => {
                (self.next, self.has_value) = (found.next, found.has_value);
                self.at = found.at.clone();
            }
            None => out
                .line(&header(&stream_id(), &ty))
                .map_err(failed(&self.target))?,
        }
        self.out = Some(out);
        if let Target::File(path, _) = &self.target {
            let length = std::fs::metadata(path).map_err(failed(&self.target))?;
            self.length = length.len();
        }
        let known = self.has_value && self.at != no_positions();
        Ok(known.then(|| self.at.clone()))
    }

    fn reset(&mut self, value: &Held, at: &Positions) -> Result<()> {
        let ty = self.ty.clone().expect("begin was called");
        let (n, moved) = (self.next, self.moved(at)?);
        self.send(|out, target| {
            set_lines(n, moved.as_ref(), &ty, value, false, |line| {
                out.line(&line).map_err(failed(target))
            })
        })?;
        (self.at, self.has_value) = (at.clone(), true);
        Ok(())
    }

    fn apply(&mut self, change: Option<&Change>, at: &Positions) -> Result<()> {
        let moved = self.moved(at)?;
        if change.is_none() && moved.is_none() {
            return Ok(());
        }
        if change.is_some() && !self.has_value {
            return Err(PackageError::new("a change before the value"));
        }
        let ty = self.ty.clone().expect("begin was called");
        let line = message(self.next, moved.as_ref(), |out| {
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
        Ok(Written {
            rows: self.messages,
            to: match &self.target {
                Target::Standard => None,
                Target::File(_, name) => Some(name.clone()),
            },
        })
    }
}
