//! A log read message by message, and the value it gives.

use std::sync::Arc;
use std::time::Duration;

use nql::change::{apply, Change, Held, Key, Rows};
use nql::package::prelude::*;
use nql::package::{Lines, Result, Unpack};
use nql::types::element::Kind;
use nql::types::time::Timestamp;

use crate::message::{merge, no_positions, After, Body, Line, TORN};
use crate::{decode, types};

/// How long a wait goes on before the run is asked whether it is cancelled.
pub(crate) const SLICE: Duration = Duration::from_millis(50);

/// The first bytes of a zstd frame.
const MAGIC: [u8; 4] = [0x28, 0xb5, 0x2f, 0xfd];

/// Unpacks zstd, told by the first bytes, and passes on anything else.
#[derive(Default)]
pub(crate) struct Sniff {
    head: Vec<u8>,
    decided: bool,
    zstd: Option<zstd::stream::write::Decoder<'static, Vec<u8>>>,
}

impl Unpack for Sniff {
    fn unpack(&mut self, packed: &[u8], out: &mut Vec<u8>) -> std::io::Result<()> {
        use std::io::Write;
        let mut packed = packed;
        let head;
        if !self.decided {
            self.head.extend_from_slice(packed);
            let start = &self.head[..self.head.len().min(MAGIC.len())];
            if start.len() < MAGIC.len() && MAGIC.starts_with(start) {
                return Ok(());
            }
            self.decided = true;
            if start == MAGIC {
                self.zstd = Some(zstd::stream::write::Decoder::new(Vec::new())?);
            }
            head = std::mem::take(&mut self.head);
            packed = &head;
        }
        match &mut self.zstd {
            Some(decoder) => {
                decoder.write_all(packed)?;
                decoder.flush()?;
                out.append(decoder.get_mut());
            }
            None => out.extend_from_slice(packed),
        }
        Ok(())
    }
}

/// What one whole message did.
pub(crate) struct Step {
    /// The value before; None: there was none.
    pub before: Option<Held>,
    /// None: only positions moved.
    pub change: Option<Change>,
}

/// The state of a log at the last whole message.
#[derive(Clone)]
pub(crate) struct Replay {
    name: Arc<str>,
    /// The type of the value, and as the header writes it.
    ty: NqlType,
    written: String,
    /// The writer's run whose header was last.
    pub stream: String,
    /// The last message's.
    pub n: Option<u64>,
    /// The stream of that message: with `n`, where the log was read to.
    pub read_stream: String,
    /// The logs that started before this one in the file.
    pub restarts: u64,
    pub at: Value,
    /// The last message's time.
    pub time: Option<Timestamp>,
    pub value: Option<Held>,
    /// A value whose parts are still coming: its message and rows so far.
    parts: Option<(u64, Rows)>,
    /// Whoever reads holds the value: changes are only passed on.
    pub changes_only: bool,
}

impl Replay {
    /// Of a log of values of `ty`, which its headers write as `written`.
    pub fn new(name: Arc<str>, ty: NqlType, written: String) -> Replay {
        Replay {
            name,
            ty,
            written,
            stream: String::new(),
            n: None,
            read_stream: String::new(),
            restarts: 0,
            at: no_positions(),
            time: None,
            value: None,
            parts: None,
            changes_only: false,
        }
    }

    /// Takes line `number`; what a message did, once it is whole.
    pub fn line(&mut self, text: &[u8], number: u64) -> Result<Option<Step>> {
        let name = self.name.clone();
        let fail = |what: String| PackageError::new(format!("{name}:{number}: {what}"));
        let (n, moved, time, body) = match Line::parse(text, &name, number)? {
            Line::Header { stream, ty, after } => {
                if types::write(&self.ty) != ty && self.written != ty {
                    return Err(fail(format!(
                        "the type changed from {} to {ty}",
                        self.written
                    )));
                }
                self.header(stream, after).map_err(fail)?;
                return Ok(None);
            }
            Line::Message {
                n,
                moved,
                time,
                body,
            } => (n, moved, time, body),
        };

        // Each message follows the last; the parts of one share their number.
        let expected = match (&self.parts, self.n) {
            (Some((n, _)), _) => *n,
            (None, last) => last.map_or(0, |last| last + 1),
        };
        if n != expected {
            return Err(fail(format!(
                "message n={n} where n={expected} was expected"
            )));
        }

        let change = match body {
            Body::Set { value, more } => {
                let value = decode::held(&self.ty, &value).map_err(|e| fail(e.0.into()))?;
                let Some(value) = self.join(n, value, more).map_err(|e| fail(e.0.into()))? else {
                    return Ok(None);
                };
                Some(Change::Set(value))
            }
            Body::Change(_) | Body::Progress if self.parts.is_some() => {
                return Err(fail("a value's parts stop before the last".to_string()));
            }
            Body::Change(raw) => decode::change(&self.ty, &raw).map_err(|e| fail(e.0.into()))?,
            Body::Progress => None,
        };
        if let Some(moved) = moved {
            self.at = merge(&self.at, &moved).map_err(|e| fail(e.0.into()))?;
        }
        let before = self.value.clone();
        self.value = match (&change, &before) {
            _ if self.changes_only => None,
            (Some(Change::Set(value)), _) => Some(value.clone()),
            (Some(change), Some(value)) => {
                Some(apply(value, change).map_err(|e| fail(e.to_string()))?)
            }
            (Some(_), None) => return Err(fail("a change before the value".to_string())),
            (None, _) => before.clone(),
        };
        self.n = Some(n);
        self.time = time;
        self.read_stream.clone_from(&self.stream);
        Ok(Some(Step { before, change }))
    }

    /// A writer started: what there is stays where it goes on from the last
    /// message read, and is dropped where it starts a log of its own.
    fn header(&mut self, stream: String, after: Option<After>) -> std::result::Result<(), String> {
        // A value whose parts stopped here was never whole.
        self.parts = None;
        let started = !self.stream.is_empty();
        let previous = std::mem::replace(&mut self.stream, stream);
        match after {
            Some(after) if started => {
                if after.stream != previous || Some(after.n) != self.n {
                    return Err(format!(
                        "goes on from message n={} of stream {}, which is not the last read: \
                         messages were lost",
                        after.n, after.stream
                    ));
                }
            }
            // The file starts here: its numbers go on, its value is to come.
            Some(after) => self.n = Some(after.n),
            None => {
                self.restarts += u64::from(started);
                (self.n, self.value, self.time) = (None, None, None);
                self.at = no_positions();
                self.read_stream.clear();
            }
        }
        Ok(())
    }

    /// Adds a part to those of message `n`; the value, once whole.
    fn join(&mut self, n: u64, part: Held, more: bool) -> Result<Option<Held>> {
        let whole = match self.parts.take() {
            None if !more => return Ok(Some(part)),
            None => match part {
                Held::List(rows) => rows,
                _ => return Err(PackageError::new("only a list comes in parts")),
            },
            Some((_, mut rows)) => {
                let Held::List(part) = part else {
                    return Err(PackageError::new("only a list comes in parts"));
                };
                for (id, place, value) in part.iter() {
                    add(&mut rows, id, place, value.clone())?;
                }
                rows
            }
        };
        if more {
            self.parts = Some((n, whole));
            return Ok(None);
        }
        Ok(Some(Held::List(whole)))
    }

    /// Whether the value is a list, and the type of its elements.
    pub fn item(ty: &NqlType) -> (bool, &NqlType) {
        match &ty.kind {
            Kind::List(list) => (true, &list.item),
            _ => (false, ty),
        }
    }
}

fn add(rows: &mut Rows, id: Key, place: Key, value: Held) -> Result<()> {
    if rows.get(&id).is_some() || rows.occupant(&place).is_some() {
        return Err(PackageError::new(format!("two elements at {id}")));
    }
    rows.insert(id, place, value);
    Ok(())
}

/// A log's lines as they come, replayed.
pub(crate) struct Cursor {
    pub lines: Lines,
    pub replay: Replay,
    /// The number of the last line taken.
    number: u64,
}

impl Cursor {
    pub fn new(lines: Lines, replay: Replay, number: u64) -> Cursor {
        Cursor {
            lines,
            replay,
            number,
        }
    }

    /// The next message among the lines at hand.
    pub fn step(&mut self) -> Result<Option<Step>> {
        while let Some((_, text)) = self.lines.take()? {
            self.number += 1;
            if text.is_empty() || text.last() == Some(&TORN) {
                continue;
            }
            if let Some(step) = self.replay.line(text, self.number)? {
                return Ok(Some(step));
            }
        }
        Ok(None)
    }
}
