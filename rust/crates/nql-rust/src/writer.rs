//! A query's result as `Vec<T>`.
//!
//! `query::<T>(&session, text)` belongs here once there is a session: it plans
//! the query, runs it into a `VecWriter<T>` and gives the rows.

use nql::package::prelude::*;

use crate::plan::{check, Nql, Plan};
use crate::Result;

/// Collects the rows of a result, or its one value where it is not a list. The
/// result's type is checked against `T` in `begin`, before the query runs.
pub struct VecWriter<T> {
    rows: Vec<T>,
    plan: Option<Plan<T>>,
}

impl<T: Nql> VecWriter<T> {
    pub fn new() -> VecWriter<T> {
        VecWriter {
            rows: Vec::new(),
            plan: None,
        }
    }

    pub fn into_vec(self) -> Vec<T> {
        self.rows
    }
}

impl<T: Nql> Default for VecWriter<T> {
    fn default() -> Self {
        VecWriter::new()
    }
}

impl<T: Nql> Writer for VecWriter<T> {
    fn begin(&mut self, ty: &NqlType) -> Result<()> {
        let row = match &ty.kind {
            Kind::List(items) => &*items.item,
            _ => ty,
        };
        self.rows.clear();
        self.plan = Some(check(row)?);
        Ok(())
    }

    fn write(&mut self, rows: Vec<Value>) -> Result<()> {
        let plan = self.plan.as_ref().expect("begin was called");
        for row in rows {
            self.rows.push(plan.read(row)?);
        }
        Ok(())
    }

    fn finish(&mut self) -> Result<Written> {
        Ok(Written {
            rows: self.rows.len() as u64,
            to: None,
        })
    }

    fn abort(&mut self) {
        self.rows.clear();
    }
}
