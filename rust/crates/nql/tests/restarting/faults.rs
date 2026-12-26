//! A place and a state in memory that stop working at a chosen point, as a
//! process that is killed there.

use std::sync::{Arc, Mutex};

use nql::change::{apply, Change, Held};
use nql::package::{PackageError, Positions, Replica, Result, Shape, Written};
use nql::types::ty::NqlType;
use nql::types::value::Value;

/// How many points are passed before one fails, and every one after it.
#[derive(Clone, Default)]
pub struct Faults(Arc<Mutex<Option<u32>>>);

impl Faults {
    pub fn after(&self, points: u32) {
        *self.0.lock().unwrap() = Some(points);
    }

    pub fn none(&self) {
        *self.0.lock().unwrap() = None;
    }

    fn point(&self) -> Result<()> {
        match self.0.lock().unwrap().as_mut() {
            Some(0) => Err(PackageError::new("killed")),
            Some(left) => {
                *left -= 1;
                Ok(())
            }
            None => Ok(()),
        }
    }
}

#[derive(Default)]
pub struct Stored {
    pub value: Option<Held>,
    pub at: Option<Positions>,
    /// Every value it has been at, with the positions.
    pub history: Vec<(Held, Positions)>,
}

/// What outlives the process.
#[derive(Clone, Default)]
pub struct Memory(pub Arc<Mutex<Stored>>);

pub struct MemoryReplica {
    /// Holds no positions, as a file that is written whole.
    pub whole: bool,
    memory: Memory,
    faults: Faults,
}

impl Memory {
    pub fn replica(&self, faults: &Faults) -> Box<MemoryReplica> {
        Box::new(MemoryReplica {
            whole: false,
            memory: self.clone(),
            faults: faults.clone(),
        })
    }

    pub fn rows(&self) -> Vec<Value> {
        let held = self.0.lock().unwrap();
        match held.value.as_ref().map(Held::to_value) {
            Some(Value::List(rows)) => rows,
            _ => Vec::new(),
        }
    }

    fn set(&self, value: Held, at: &Positions) {
        let mut held = self.0.lock().unwrap();
        held.history.push((value.clone(), at.clone()));
        held.value = Some(value);
        held.at = Some(at.clone());
    }
}

impl Replica for MemoryReplica {
    fn holds_positions(&self, _ty: &NqlType) -> bool {
        !self.whole
    }

    fn begin(&mut self, _shape: &Shape) -> Result<Option<Positions>> {
        self.faults.point()?;
        let at = self.memory.0.lock().unwrap().at.clone();
        Ok(at.filter(|_| !self.whole))
    }

    fn reset(&mut self, value: &Held, at: &Positions) -> Result<()> {
        self.faults.point()?;
        self.memory.set(value.clone(), at);
        self.faults.point()
    }

    fn apply(&mut self, change: Option<&Change>, at: &Positions) -> Result<()> {
        self.faults.point()?;
        let value = self.memory.0.lock().unwrap().value.clone();
        let value = value.ok_or_else(|| PackageError::new("a change before the value"))?;
        let value = match change {
            Some(change) => apply(&value, change).map_err(|e| PackageError::new(e.to_string()))?,
            None => value,
        };
        self.memory.set(value, at);
        self.faults.point()
    }

    fn finish(&mut self) -> Result<Written> {
        Ok(Written { rows: 0, to: None })
    }
}
