//! What the rules that keep a list's elements in an order share: the ids a
//! step touched, and the errors that make the list one.

use super::{At, Look, Rule, Updated, When};
use crate::change::{Change, Held, Key};
use crate::maintain::tables::{path_key, Kept, Table};
use crate::types::value::Value;

/// The ids of the elements the list changes `changes` name, each once.
pub(super) fn changed_ids(changes: &[Option<&Change>]) -> Vec<Key> {
    let mut ids: Vec<Key> = changes
        .iter()
        .filter_map(|change| match change {
            Some(Change::List(list)) => Some(list.entries()),
            _ => None,
        })
        .flatten()
        .map(|(id, _)| id.clone())
        .collect();
    ids.sort();
    ids.dedup();
    ids
}

/// The elements that make a row's list an error, by the row's path and then
/// where the element is; the first of them is what the list is.
#[derive(Default)]
pub(super) struct Failures(Table<Value>);

impl Failures {
    pub fn kept(&self) -> Kept<'_> {
        Kept::Values(&self.0)
    }

    pub fn begin(&self) {
        self.0.begin();
    }

    pub fn first(&self, at: At, when: When) -> Option<Value> {
        let first = self.0.first_under(when, &path_key(at.row));
        first.map(|(_, error)| error)
    }

    pub fn note(&self, at: At, place: &Key, error: Value) {
        self.0.insert(path_key(at.row).join(place), error);
    }

    pub fn forget(&self, at: At, place: &Key) {
        self.0.remove(&path_key(at.row).join(place));
    }

    pub fn remove(&self, at: At) {
        self.0.remove_under(&path_key(at.row));
    }

    /// The change of a row whose tables are up to date: of the error it is,
    /// else of the elements `touched`. `before` is the error it was.
    pub fn updated<R: Rule + ?Sized>(
        &self,
        rule: &R,
        at: At,
        look: &Look,
        before: Option<Value>,
        touched: Vec<Key>,
    ) -> Updated {
        match (before, self.first(at, When::After)) {
            (before, Some(error)) => Updated::Change(
                (before.as_ref() != Some(&error)).then(|| Change::Set(Held::Value(error))),
            ),
            (Some(_), None) => Updated::Change(Some(Change::Set(look.row(rule, at, When::After)))),
            (None, None) => Updated::Touched(touched),
        }
    }
}
