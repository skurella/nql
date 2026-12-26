//! The lines of one stream, for a package that carries them itself.

use nql::change::{Change, Held};
use nql::package::prelude::*;
use nql::package::Result;
use nql::types::time::Timestamp;

use crate::message::{header, message, moved, no_positions, stream_id};
use crate::write::set_lines;
use crate::{encode, types};

/// Writes the header and the messages of a stream, numbered; each line ends
/// with a new line.
pub struct Encoder {
    ty: NqlType,
    next: u64,
    at: Value,
    /// When the source committed what the next message says.
    time: Option<Timestamp>,
}

impl Encoder {
    /// A stream of values of `ty`; with `from`, one that goes on at that
    /// message number from those positions, its header written before.
    pub fn new(ty: &NqlType, from: Option<(u64, Value)>) -> Encoder {
        let (next, at) = from.unwrap_or_else(|| (0, no_positions()));
        Encoder {
            ty: ty.clone(),
            next,
            at,
            time: None,
        }
    }

    /// The number of the next message.
    pub fn next_number(&self) -> u64 {
        self.next
    }

    /// The next message's `time`.
    pub fn at_time(&mut self, time: Option<Timestamp>) {
        self.time = time;
    }

    pub fn header(&self) -> String {
        header(&stream_id(), &types::write(&self.ty), None)
    }

    /// The message that sets the value, a large list in parts.
    pub fn set(&mut self, value: &Held, at: &Positions) -> Result<Vec<String>> {
        let moved = moved(&self.at, at);
        let mut lines = Vec::new();
        let time = self.time.take();
        set_lines(
            self.next,
            moved.as_ref(),
            time,
            &self.ty,
            value,
            false,
            |line| {
                lines.push(line);
                Ok(())
            },
        )?;
        self.next += 1;
        self.at = at.clone();
        Ok(lines)
    }

    /// The message of a change; None where nothing changed and nothing moved.
    pub fn change(&mut self, change: Option<&Change>, at: &Positions) -> Option<String> {
        let moved = moved(&self.at, at);
        if change.is_none() && moved.is_none() {
            return None;
        }
        let line = message(self.next, moved.as_ref(), self.time.take(), |out| {
            if let Some(change) = change {
                out.push_str(",\"change\":");
                encode::change(out, &self.ty, change);
            }
        });
        self.next += 1;
        self.at = at.clone();
        Some(line)
    }
}
