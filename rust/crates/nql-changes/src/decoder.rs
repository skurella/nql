//! The lines of streams, for a package that carries them itself.

use std::sync::Arc;

use nql::change::{Change, Held};
use nql::package::prelude::*;
use nql::package::Result;
use nql::types::time::Timestamp;

use crate::message::Line;
use crate::replay::Replay;
use crate::types;

/// What one whole message said.
pub struct Said {
    /// None: only positions moved.
    pub change: Option<Change>,
    /// The number of the message.
    pub n: u64,
    /// When the source committed it, where it says.
    pub time: Option<Timestamp>,
}

/// Reads a header and the lines after it, as an [`Encoder`](crate::Encoder)
/// wrote them. A clone made after the header reads the same stream again.
#[derive(Clone)]
pub struct Decoder {
    replay: Replay,
    ty: NqlType,
    lines: u64,
}

impl Decoder {
    /// Of the stream that starts with the line `header`, named `name` in
    /// errors.
    pub fn new(name: &str, header: &[u8], context: &Context) -> Result<Decoder> {
        let Line::Header { ty: written, .. } = Line::parse(header, name, 1)? else {
            return Err(PackageError::new(format!(
                "{name}: does not start with a header"
            )));
        };
        let ty = types::read(&written, context.parse_type)
            .map_err(|e| e.while_(format!("{name}: the type of its header")))?;
        let mut replay = Replay::new(Arc::from(name), ty.clone(), written);
        replay.line(header, 1)?;
        Ok(Decoder {
            replay,
            ty,
            lines: 1,
        })
    }

    /// The type of the value.
    pub fn ty(&self) -> &NqlType {
        &self.ty
    }

    /// Goes on after message `n`, for a reader that holds the value up to
    /// there: the changes are passed on and no value is kept here.
    pub fn resume(&mut self, n: u64) {
        self.replay.n = Some(n);
        self.replay.changes_only = true;
    }

    /// Takes the next line; what a message said, once it is whole.
    pub fn line(&mut self, text: &[u8]) -> Result<Option<Said>> {
        self.lines += 1;
        let step = self.replay.line(text, self.lines)?;
        Ok(step.map(|step| Said {
            change: step.change,
            n: self.replay.n.expect("a message was taken"),
            time: self.replay.time,
        }))
    }

    /// The value as the messages so far give it; None before one has, and
    /// after [`resume`](Decoder::resume).
    pub fn value(&self) -> Option<&Held> {
        self.replay.value.as_ref()
    }

    /// The number of the last message.
    pub fn number(&self) -> Option<u64> {
        self.replay.n
    }
}
