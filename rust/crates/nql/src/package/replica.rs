//! A place a value is kept current: a table, a file, a topic. [`Rewritten`]
//! makes one of any package's writer.

use std::time::{Duration, Instant};

use super::{PackageError, Result, Writer, Written};
use crate::change::{apply, Change, Held};
use crate::types::time::Timestamp;
use crate::types::ty::NqlType;
use crate::types::value::Value;

/// Positions of every log, by the source's name: a `dynamic` object. A
/// position holds no nulls.
pub type Positions = Value;

/// What a kept value looks like to the place that keeps it.
#[derive(Clone, Debug)]
pub struct Shape {
    pub ty: NqlType,
    /// Of a list: the fields of a row whose values, in this order, make up
    /// its id, where the query carries them all.
    pub key: Option<Vec<String>>,
    /// Rows only come and never change.
    pub grows: bool,
}

/// Where a value that changes is kept. `begin`, then `reset` and `apply`, then
/// `finish`.
pub trait Replica: Send {
    /// What it takes for itself, each as a message would name it: two replicas
    /// that claim the same would undo or stop each other, and are not kept at
    /// once.
    fn claims(&self) -> Vec<String> {
        Vec::new()
    }

    /// Before `begin`: the value is started over, so a place this made itself
    /// that no longer fits it may be made anew.
    fn rebuild(&mut self) {}

    /// What it already holds, by the positions of its last commit; None:
    /// nothing to go on from. An error where it cannot take a value of this
    /// shape, or its changes, before anything runs.
    fn begin(&mut self, shape: &Shape) -> Result<Option<Positions>>;

    /// Whether a later run can go on from what it holds of a value of this
    /// shape, by its positions and with changes alone. One that cannot is
    /// given the whole value again, which whoever follows then has to keep.
    fn holds_positions(&self, _shape: &Shape) -> bool {
        true
    }

    /// When the source committed what the next `reset` or `apply` brings; None
    /// where it does not say. For a replica that records it.
    fn at_time(&mut self, _time: Option<Timestamp>) {}

    /// The whole value anew.
    fn reset(&mut self, value: &Held, at: &Positions) -> Result<()>;

    /// A change, and the positions it brings the value up to: both or neither.
    /// No change: only the positions moved. Fails where another writer has
    /// moved the replica on since.
    fn apply(&mut self, change: Option<&Change>, at: &Positions) -> Result<()>;

    /// Nothing has come for a while: what is held back can be written.
    fn idle(&mut self) -> Result<()> {
        Ok(())
    }

    fn finish(&mut self) -> Result<Written>;
}

type Create = dyn Fn() -> Result<Box<dyn Writer>> + Send;

/// A replica in a file a [`Writer`] writes: it holds the value and writes it
/// whole again, at most every so often and at `finish`. It holds no positions,
/// so a run starts over.
pub struct Rewritten {
    create: Box<Create>,
    every: Duration,
    ty: Option<NqlType>,
    value: Option<Held>,
    /// When the value was last written, and what that wrote.
    written: Option<(Instant, Written)>,
    /// The value has changed since.
    behind: bool,
}

impl Rewritten {
    /// `create` makes a writer of the same file each time.
    pub fn new(
        create: impl Fn() -> Result<Box<dyn Writer>> + Send + 'static,
        every: Duration,
    ) -> Rewritten {
        Rewritten {
            create: Box::new(create),
            every,
            ty: None,
            value: None,
            written: None,
            behind: false,
        }
    }

    fn write(&mut self) -> Result<()> {
        let (Some(ty), Some(value)) = (&self.ty, &self.value) else {
            return Ok(());
        };
        let rows = match value.to_value() {
            Value::List(rows) => rows,
            one => vec![one],
        };
        let mut writer = (self.create)()?;
        let written = writer
            .begin(ty)
            .and_then(|()| writer.write(rows))
            .and_then(|()| writer.finish());
        let written = written.inspect_err(|_| writer.abort())?;
        self.written = Some((Instant::now(), written));
        self.behind = false;
        Ok(())
    }

    fn write_when_due(&mut self) -> Result<()> {
        let due = self
            .written
            .as_ref()
            .is_none_or(|(at, _)| at.elapsed() >= self.every);
        if self.behind && due {
            self.write()?;
        }
        Ok(())
    }
}

impl Replica for Rewritten {
    fn holds_positions(&self, _shape: &Shape) -> bool {
        false
    }

    fn begin(&mut self, shape: &Shape) -> Result<Option<Positions>> {
        // A writer refuses a type it cannot write here, and leaves no file.
        let mut writer = (self.create)()?;
        let begun = writer.begin(&shape.ty);
        writer.abort();
        begun?;
        self.ty = Some(shape.ty.clone());
        Ok(None)
    }

    fn reset(&mut self, value: &Held, _at: &Positions) -> Result<()> {
        self.value = Some(value.clone());
        self.behind = true;
        self.write_when_due()
    }

    fn apply(&mut self, change: Option<&Change>, _at: &Positions) -> Result<()> {
        if let Some(change) = change {
            let value = self.value.as_ref();
            let value = value.ok_or_else(|| PackageError::new("a change before the value"))?;
            let new = apply(value, change).map_err(|e| PackageError::new(e.to_string()))?;
            self.value = Some(new);
            self.behind = true;
        }
        self.write_when_due()
    }

    fn idle(&mut self) -> Result<()> {
        self.write_when_due()
    }

    fn finish(&mut self) -> Result<Written> {
        if self.behind {
            self.write()?;
        }
        match &self.written {
            Some((_, written)) => Ok(written.clone()),
            None => Err(PackageError::new("no value was given to write")),
        }
    }
}
