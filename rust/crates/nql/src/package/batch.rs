//! Rows on their way from a reader.

use std::collections::HashMap;

use super::{Limit, Result};
use crate::types::value::Value;

/// How many rows a reader that makes its own batches puts in one.
pub const BATCH_ROWS: usize = 4096;

/// Some rows, and which key each is of. Opaque, so that it can later hold
/// columns: read it through its methods.
#[derive(Clone, Debug, Default)]
pub struct Batch {
    rows: Vec<Value>,
    /// The index of each row's key; None: all are of the first key.
    keys: Option<Vec<u32>>,
    /// The partition the rows are of, for a source that has several.
    part: i64,
}

impl Batch {
    /// Rows of the one key a source is read with.
    pub fn of_rows(rows: Vec<Value>) -> Batch {
        Batch {
            rows,
            keys: None,
            part: 0,
        }
    }

    /// Rows, each with the index of its key among those asked for.
    pub fn keyed(rows: impl IntoIterator<Item = (usize, Value)>) -> Batch {
        let (keys, rows) = rows
            .into_iter()
            .map(|(key, row)| (u32::try_from(key).expect("a key index"), row))
            .unzip();
        Batch {
            rows,
            keys: Some(keys),
            part: 0,
        }
    }

    /// Rows of the partition `part`, in the order they came there.
    pub fn of_partition(part: i64, rows: Vec<Value>) -> Batch {
        Batch {
            rows,
            keys: None,
            part,
        }
    }

    pub fn part(&self) -> i64 {
        self.part
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn rows(&self) -> &[Value] {
        &self.rows
    }

    pub fn into_rows(self) -> Vec<Value> {
        self.rows
    }

    /// Each row with the index of its key.
    pub fn into_keyed(self) -> impl Iterator<Item = (usize, Value)> {
        let keys = self.keys;
        self.rows.into_iter().enumerate().map(move |(i, row)| {
            let key = keys.as_ref().map_or(0, |keys| keys[i] as usize);
            (key, row)
        })
    }
}

/// The batches of a read, made as they are asked for: a reader that can stream
/// holds only one at a time.
pub struct Batches(Box<dyn Iterator<Item = Result<Batch>> + Send>);

impl Batches {
    pub fn new(batches: impl Iterator<Item = Result<Batch>> + Send + 'static) -> Batches {
        Batches(Box::new(batches))
    }

    /// All the rows of a source at once.
    pub fn of_rows(rows: Vec<Value>) -> Batches {
        Batches::new(std::iter::once(Ok(Batch::of_rows(rows))))
    }

    /// A source's value: a list's elements are its rows, anything else is one row.
    pub fn of_value(value: Value) -> Batches {
        match value {
            Value::List(rows) => Batches::of_rows(rows),
            one => Batches::of_rows(vec![one]),
        }
    }

    /// The rows of several keys, each with its key's index.
    pub fn keyed(rows: impl IntoIterator<Item = (usize, Value)>) -> Batches {
        Batches::new(std::iter::once(Ok(Batch::keyed(rows))))
    }

    /// A source's rows one by one, put into batches here.
    pub fn from_rows(rows: impl Iterator<Item = Result<Value>> + Send + 'static) -> Batches {
        let mut rows = rows.fuse();
        Batches::new(std::iter::from_fn(move || {
            let mut batch = Vec::new();
            for row in rows.by_ref().take(BATCH_ROWS) {
                match row {
                    Ok(row) => batch.push(row),
                    Err(error) => return Some(Err(error)),
                }
            }
            (!batch.is_empty()).then(|| Ok(Batch::of_rows(batch)))
        }))
    }

    /// The rows of each key that `limit` takes. A source's rows, of its one
    /// key, are read no further than it needs.
    pub fn limited(mut self, limit: Option<Limit>) -> Batches {
        let Some(Limit { skip, take }) = limit else {
            return self;
        };
        let end = take.map_or(u64::MAX, |take| skip.saturating_add(take));
        // The rows seen of each key.
        let mut seen: HashMap<usize, u64> = HashMap::new();
        let mut done = take == Some(0);
        Batches::new(std::iter::from_fn(move || {
            if done {
                return None;
            }
            let batch = match self.next()? {
                Ok(batch) => batch,
                Err(error) => return Some(Err(error)),
            };
            let keyed = batch.keys.is_some();
            let rows: Vec<(usize, Value)> = batch
                .into_keyed()
                .filter(|(key, _)| {
                    let count = seen.entry(*key).or_insert(0);
                    *count += 1;
                    *count > skip && *count <= end
                })
                .collect();
            if !keyed {
                done = seen.get(&0).is_some_and(|&count| count >= end);
                let rows = rows.into_iter().map(|(_, row)| row).collect();
                return Some(Ok(Batch::of_rows(rows)));
            }
            Some(Ok(Batch::keyed(rows)))
        }))
    }

    /// Every row, of all keys: for tests and small reads.
    pub fn collect_rows(self) -> Result<Vec<Value>> {
        let mut rows = Vec::new();
        for batch in self {
            rows.extend(batch?.into_rows());
        }
        Ok(rows)
    }
}

impl Iterator for Batches {
    type Item = Result<Batch>;

    fn next(&mut self) -> Option<Result<Batch>> {
        self.0.next()
    }
}
