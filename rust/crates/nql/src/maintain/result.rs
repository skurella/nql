//! The result of a view saved beside it, entry by entry, for a place that is
//! written anew from it after a restart: the view then keeps no more than the
//! result needs. `result.rows` has a row of a result that is a list by its id,
//! `result.rows.whole` another result, whole, and `result.rows.given` says that
//! there is a result, which a list with no rows would not.

use super::save::{decode_row, Entry, Noted, Stored};
use crate::change::bytes::{self, decode};
use crate::change::{apply, Change, Held, Key, Mismatch, Rows};

/// The nodes of its entries start so.
pub const RESULT: &str = "result.rows";
const GIVEN: &str = "result.rows.given";

/// The result as the changes given so far make it.
#[derive(Default)]
pub struct Result {
    value: Option<Held>,
    noted: Option<Noted>,
    /// That there is a result has been saved.
    marked: bool,
}

impl Result {
    /// What was saved: the entries whose nodes start with [`RESULT`]. None
    /// where one of them cannot be read.
    pub fn load(entries: Vec<Stored>) -> Option<Result> {
        if entries.is_empty() {
            return Some(Result::default());
        }
        let mut rows = Vec::new();
        let mut whole = None;
        for (node, key, value) in entries {
            match node.as_str() {
                GIVEN => {}
                RESULT => rows.push(decode_row(Key::stored(&key), &value)?),
                _ => whole = Some(decode(&value, bytes::Reader::held)?),
            }
        }
        let value = whole.unwrap_or_else(|| Held::List(Rows::from_keyed(rows)));
        Some(Result {
            noted: Some(Noted::new(value.clone(), false)),
            value: Some(value),
            marked: true,
        })
    }

    pub fn value(&self) -> Option<&Held> {
        self.value.as_ref()
    }

    /// Takes a change of the result; the first one sets it.
    pub fn apply(&mut self, change: &Change) -> std::result::Result<(), Mismatch> {
        let noted = self
            .noted
            .get_or_insert_with(|| Noted::new(Held::List(Rows::from_keyed([])), true));
        noted.note(change);
        let new = match (&self.value, change) {
            (_, Change::Set(new)) => new.clone(),
            (Some(value), change) => apply(value, change)?,
            (None, _) => return Ok(()),
        };
        self.value = Some(new);
        Ok(())
    }

    /// The entries that differ since this was last asked.
    pub fn changes(&mut self) -> Vec<Entry> {
        let mut out = Vec::new();
        if let (Some(noted), Some(value)) = (&mut self.noted, &self.value) {
            noted.changes(RESULT, value, &mut out);
            if !std::mem::replace(&mut self.marked, true) {
                out.push(Entry {
                    node: GIVEN.to_string(),
                    key: Vec::new(),
                    value: Some(Vec::new()),
                });
            }
        }
        out
    }
}
