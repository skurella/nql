//! What a view holds, as entries of one flat keyed list, so that it can be
//! stored and a view made from it in place of a first step.
//!
//! An entry is a `node`, a `key` within it and the bytes of a value
//! ([`bytes`]). `node` names, for the plan the view was made from:
//!
//! - `s0`, `s1`, …: the rows of a source by their ids, in the order of
//!   [`View::sources`]; `s0.whole`: a source that is no list, whole.
//! - `12.members`: the table `members` of the rule of the plan's node 12.
//! - `result.walks`: rows are no longer taken as columns, after an error.
//! - `result.errors` and `result.pending`: the errors the result holds, and its
//!   change that waits while it is one.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use super::errors::Errors;
use super::pending::Pending;
use super::sources::SourceId;
use super::view::View;
use crate::change::bytes::{self, decode, encode};
use crate::change::{Change, Held, Key, Rows};
use crate::error::ExecutionError;
use crate::plan::format::{format_lqp, TypeFormatter};
use crate::types::value::Value;

/// An entry as it is stored: its node, key and the bytes of its value.
pub type Stored = (String, Vec<u8>, Vec<u8>);

/// One entry that differs from the last save; no value: removed.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub node: String,
    pub key: Vec<u8>,
    pub value: Option<Vec<u8>>,
}

fn entry(node: impl Into<String>, key: &Key, value: Option<Vec<u8>>) -> Entry {
    Entry {
        node: node.into(),
        key: key.as_bytes().to_vec(),
        value,
    }
}

/// A row of a list as it is saved: its id, its place and its value.
pub(super) fn decode_row(key: Key, value: &[u8]) -> Option<(Key, Key, Held)> {
    let (place, held) = decode(value, |r| {
        let place = match r.number()? {
            0 => None,
            _ => Some(r.key()?),
        };
        Some((place, r.held()?))
    })?;
    Some((key.clone(), place.unwrap_or(key), held))
}

/// What a source held when it was last saved, and what has changed since.
pub(super) struct Noted {
    told: Held,
    /// Whether all of it is to be saved anew.
    all: bool,
    touched: BTreeSet<Key>,
    /// Whether an entry for the whole value is stored.
    whole: bool,
}

impl Noted {
    pub fn new(told: Held, all: bool) -> Noted {
        let whole = !all && !matches!(told, Held::List(_));
        Noted {
            told,
            all,
            touched: BTreeSet::new(),
            whole,
        }
    }

    pub fn note(&mut self, change: &Change) {
        match change {
            Change::List(list) => {
                let ids = list.entries().iter().map(|(id, _)| id.clone());
                self.touched.extend(ids);
            }
            _ => self.all = true,
        }
    }

    pub fn changes(&mut self, node: &str, now: &Held, out: &mut Vec<Entry>) {
        let row = |rows: &Rows, id: &Key| {
            let value = rows.get(id)?;
            let place = rows.place(id).filter(|place| place != id);
            Some(encode(|w| {
                w.number(u64::from(place.is_some()));
                if let Some(place) = &place {
                    w.key(place);
                }
                w.held(value);
            }))
        };
        let ids: Vec<Key> = match (&self.told, now) {
            (Held::List(_), Held::List(_)) if !self.all => {
                std::mem::take(&mut self.touched).into_iter().collect()
            }
            (told, now) => {
                if !self.all {
                    self.touched.clear();
                    return;
                }
                let ids = |value: &Held| match value {
                    Held::List(rows) => rows.iter().map(|(id, _, _)| id).collect(),
                    _ => Vec::new(),
                };
                let mut all: BTreeSet<Key> = BTreeSet::from_iter(ids(told));
                all.extend(ids(now));
                all.into_iter().collect()
            }
        };
        for id in &ids {
            let found = match now {
                Held::List(rows) => row(rows, id),
                _ => None,
            };
            let was = matches!(&self.told, Held::List(rows) if rows.get(id).is_some());
            if found.is_some() || was {
                out.push(entry(node, id, found));
            }
        }

        // A value that is no list is one entry.
        let whole = !matches!(now, Held::List(_));
        if whole || self.whole {
            let value = whole.then(|| encode(|w| w.held(now)));
            out.push(entry(format!("{node}.whole"), &Key::empty(), value));
        }
        (self.told, self.all, self.whole) = (now.clone(), false, whole);
        self.touched.clear();
    }
}

/// What of the result was last saved.
#[derive(Default)]
pub(super) struct Told {
    walks: bool,
    errors: Option<Vec<u8>>,
    pub(super) pending: Pending,
}

/// The format of what a state holds: raised with any change of what a rule
/// keeps, or of how it is written. A state of another is refused.
pub const FORMAT: u64 = 0x6e71_0005;

fn unfit(what: impl std::fmt::Display) -> ExecutionError {
    ExecutionError(format!("the state does not fit the view: {what}"))
}

impl View {
    /// From now on, notes what changes in what the view holds, so that
    /// [`changes`](View::changes) gives it. Called before the first step: the
    /// first changes are then everything.
    pub fn note_changes(&mut self) {
        for state in &mut self.sources {
            let all = self.steps == 0;
            let told = match all {
                true => state.empty(),
                false => state.value.clone(),
            };
            state.noted = Some(Noted::new(told, all));
        }
        for &node in &self.order {
            for (_, table) in self.rules.get(node).tables() {
                table.note();
            }
        }
        self.told.pending.noting = true;
    }

    /// The entries that differ since this was last asked, after
    /// [`note_changes`](View::note_changes) and a step.
    pub fn changes(&mut self) -> Vec<Entry> {
        let mut out = Vec::new();
        for (index, state) in self.sources.iter_mut().enumerate() {
            let noted = state.noted.as_mut().expect("note_changes was called");
            noted.changes(&format!("s{index}"), &state.value, &mut out);
        }
        for &node in &self.order {
            let rule = self.rules.get(node);
            let tables = rule.tables();
            assert!(
                !rule.keeps() || !tables.is_empty(),
                "the rule of {node:?} keeps what it does not give to be saved"
            );
            for (name, table) in tables {
                let name = format!("{}.{name}", node.index());
                out.extend(table.changes().into_iter().map(|(key, value)| {
                    let value = value.map(|value| encode(|w| w.value(&value)));
                    entry(name.clone(), &key, value)
                }));
            }
        }

        if self.walks && !self.told.walks {
            let value = encode(|w| w.value(&Value::Bool(true)));
            out.push(entry("result.walks", &Key::empty(), Some(value)));
            self.told.walks = true;
        }

        let errors = self.errors.to_value().map(|v| encode(|w| w.value(&v)));
        if self.told.errors != errors {
            out.push(entry("result.errors", &Key::empty(), errors.clone()));
            self.told.errors = errors;
        }
        let pending = self.told.pending.save(self.pending.as_ref());
        let pending = pending.into_iter();
        out.extend(pending.map(|(key, value)| entry("result.pending", &key, value)));
        out
    }

    /// Makes a view that has not stepped hold what was saved of one over the
    /// same plan, in place of a first step: each entry's node, key and value.
    pub fn load(
        &mut self,
        entries: impl IntoIterator<Item = Stored>,
    ) -> Result<(), ExecutionError> {
        assert_eq!(self.steps, 0, "a view is loaded before its first step");
        let mut rows: Vec<Vec<(Key, Key, Held)>> =
            self.sources.iter().map(|_| Vec::new()).collect();
        let mut wholes: BTreeMap<usize, Held> = BTreeMap::new();
        let mut tables: BTreeMap<String, _> = BTreeMap::new();
        let mut walks = false;
        for &node in &self.order {
            for (name, table) in self.rules.get(node).tables() {
                tables.insert(format!("{}.{name}", node.index()), table);
            }
        }

        for (node, key, value) in entries {
            let key = Key::stored(&key);
            let bad = || unfit(format!("an entry of {node}"));
            if let Some(source) = node.strip_prefix('s') {
                let (index, whole) = match source.strip_suffix(".whole") {
                    Some(index) => (index, true),
                    None => (source, false),
                };
                let index: usize = index.parse().map_err(|_| bad())?;
                let found = rows.get_mut(index).ok_or_else(bad)?;
                if whole {
                    let held = decode(&value, bytes::Reader::held).ok_or_else(bad)?;
                    wholes.insert(index, held);
                } else {
                    found.push(decode_row(key, &value).ok_or_else(bad)?);
                }
            } else if node == "result.walks" {
                walks = true;
            } else if node == "result.errors" {
                let found = decode(&value, bytes::Reader::value).ok_or_else(bad)?;
                self.errors.load(&found).ok_or_else(bad)?;
                self.told.errors = Some(value);
            } else if node == "result.pending" {
                self.told.pending.load(key, &value).ok_or_else(bad)?;
            } else {
                let table = tables.get(&node).ok_or_else(bad)?;
                let found = decode(&value, bytes::Reader::value).ok_or_else(bad)?;
                table.load(key, found).ok_or_else(bad)?;
            }
        }

        drop(tables);
        self.pending = self.told.pending.loaded();
        if walks {
            self.give_up_columns();
            self.told.walks = true;
        }
        for (index, (state, rows)) in self.sources.iter_mut().zip(rows).enumerate() {
            state.value = match wholes.remove(&index) {
                Some(whole) => whole,
                None => match state.empty() {
                    Held::List(_) => Held::List(Rows::from_keyed(rows)),
                    absent => absent,
                },
            };
            state.before = state.value.clone();
        }
        self.steps = 1;
        Ok(())
    }

    /// The plan the view runs, as text: its nodes are those the entries name.
    pub fn plan_text(&self) -> String {
        format_lqp(&self.plan, self.root, &mut TypeFormatter::new())
    }

    /// Reads the source `id` whole, as the first step does: for one that has no
    /// log, in a view that was loaded.
    pub fn read_source(&self, id: SourceId) -> Result<Held, ExecutionError> {
        self.sources[id.0].read(&self.catalog)
    }

    /// Whether the result holds an error.
    pub fn is_error(&self) -> bool {
        self.errors.first().is_some()
    }
}

/// One of the errors of a result, from its saved `result.errors` entry.
pub fn saved_error(entry: &[u8]) -> Option<Arc<str>> {
    let mut errors = Errors::default();
    errors.load(&decode(entry, bytes::Reader::value)?)?;
    errors.first().cloned()
}
