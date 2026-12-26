//! What a rule keeps between steps: ordered maps whose version from the
//! step's start stays readable.

use std::cell::RefCell;
use std::collections::BTreeSet;

use imbl::OrdMap;

use crate::change::Key;
use crate::stdlib::accumulator::Accumulator;
use crate::types::value::Value;

/// Before the step or after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum When {
    Before,
    After,
}

/// Rows by key. A key is the path of a row of `K`, then what the rule orders
/// by, so the entries under a row are a range.
pub(crate) struct Table<T: Clone>(RefCell<Versions<T>>);

struct Versions<T: Clone> {
    before: OrdMap<Key, T>,
    now: OrdMap<Key, T>,
    noted: Option<Noted<T>>,
}

/// What [`Table::changes`] tells the next changes from.
struct Noted<T: Clone> {
    /// The table as it was last told.
    told: OrdMap<Key, T>,
    /// The keys written or removed since.
    touched: BTreeSet<Key>,
}

impl<T: Clone> Default for Table<T> {
    fn default() -> Table<T> {
        Table(RefCell::new(Versions {
            before: OrdMap::new(),
            now: OrdMap::new(),
            noted: None,
        }))
    }
}

impl<T: Clone> Table<T> {
    /// Takes the copy that is `Before` for this step; O(1).
    pub fn begin(&self) {
        let mut versions = self.0.borrow_mut();
        versions.before = versions.now.clone();
    }

    pub fn insert(&self, key: Key, value: T) {
        let mut versions = self.0.borrow_mut();
        versions.touch(&key);
        versions.now.insert(key, value);
    }

    pub fn remove(&self, key: &Key) {
        let mut versions = self.0.borrow_mut();
        versions.touch(key);
        versions.now.remove(key);
    }

    /// From now on, notes the keys touched, for [`changes`](Table::changes).
    /// What is there counts as told.
    pub fn note(&self) {
        let mut versions = self.0.borrow_mut();
        let told = versions.now.clone();
        let touched = BTreeSet::new();
        versions.noted = Some(Noted { told, touched });
    }

    /// The entries that differ since this was last asked; None: removed.
    pub fn changes(&self) -> Vec<(Key, Option<T>)> {
        let mut versions = self.0.borrow_mut();
        let now = versions.now.clone();
        let noted = versions.noted.as_mut().expect("a table that is noted");
        let touched = std::mem::take(&mut noted.touched);
        let told = std::mem::replace(&mut noted.told, now.clone());
        touched
            .into_iter()
            .filter_map(|key| match now.get(&key) {
                Some(value) => Some((key, Some(value.clone()))),
                None => told.contains_key(&key).then_some((key, None)),
            })
            .collect()
    }

    pub fn get(&self, when: When, key: &Key) -> Option<T> {
        self.read(when, |map| map.get(key).cloned())
    }

    /// The first entry, by key, under `prefix`.
    pub fn first_under(&self, when: When, prefix: &Key) -> Option<(Key, T)> {
        self.read(when, |map| {
            let (key, value) = map.range(prefix.clone()..).next()?;
            key.starts_with(prefix)
                .then(|| (key.clone(), value.clone()))
        })
    }

    /// The entry at `index` of the `len` under `prefix`, found from the
    /// nearer end.
    pub fn nth_under(
        &self,
        when: When,
        prefix: &Key,
        index: usize,
        len: usize,
    ) -> Option<(Key, T)> {
        let back = len.checked_sub(index + 1)?;
        self.read(when, |map| {
            let under = map.range(prefix.clone()..prefix.after_all());
            let found = match index <= back {
                true => { under }.nth(index),
                false => { under }.nth_back(back),
            };
            found.map(|(key, value)| (key.clone(), value.clone()))
        })
    }

    /// The entries under `prefix`, in key order.
    pub fn under(&self, when: When, prefix: &Key) -> Vec<(Key, T)> {
        self.between(when, prefix, &prefix.after_all())
    }

    /// The entries from `first` to `last`, both included, in key order.
    pub fn between(&self, when: When, first: &Key, last: &Key) -> Vec<(Key, T)> {
        self.read(when, |map| {
            map.range(first.clone()..=last.clone())
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect()
        })
    }

    fn read<R>(&self, when: When, read: impl FnOnce(&OrdMap<Key, T>) -> R) -> R {
        let versions = self.0.borrow();
        match when {
            When::Before => read(&versions.before),
            When::After => read(&versions.now),
        }
    }

    /// Drops every entry under `prefix`.
    pub fn remove_under(&self, prefix: &Key) {
        while let Some((key, _)) = self.first_under(When::After, prefix) {
            self.remove(&key);
        }
    }
}

impl<T: Clone> Versions<T> {
    fn touch(&mut self, key: &Key) {
        if let Some(noted) = &mut self.noted {
            noted.touched.insert(key.clone());
        }
    }
}

/// One of a rule's tables, by what it holds: each entry is written and read as
/// an nql value.
pub(crate) enum Kept<'t> {
    Keys(&'t Table<Key>),
    Values(&'t Table<Value>),
    Counts(&'t Table<usize>),
    /// Two keys: a row's id and place.
    Pairs(&'t Table<(Key, Key)>),
    /// Keys alone.
    Marks(&'t Table<()>),
    Flags(&'t Table<bool>),
    /// With an accumulator of no elements, of which the others are.
    Accumulators(&'t Table<Accumulator>, &'t Accumulator),
}

/// The entries of one table that differ; None: removed.
pub(crate) type Entries = Vec<(Key, Option<Value>)>;

fn bytes_of(key: &Key) -> Value {
    Value::Bytes(key.as_bytes().into())
}

fn written<T: Clone>(table: &Table<T>, write: impl Fn(T) -> Value) -> Entries {
    let changes = table.changes().into_iter();
    changes.map(|(key, v)| (key, v.map(&write))).collect()
}

impl Kept<'_> {
    pub fn note(&self) {
        match self {
            Kept::Keys(table) => table.note(),
            Kept::Values(table) => table.note(),
            Kept::Counts(table) => table.note(),
            Kept::Pairs(table) => table.note(),
            Kept::Marks(table) => table.note(),
            Kept::Flags(table) => table.note(),
            Kept::Accumulators(table, _) => table.note(),
        }
    }

    pub fn changes(&self) -> Entries {
        match self {
            Kept::Keys(table) => written(table, |key| bytes_of(&key)),
            Kept::Pairs(table) => written(table, |(a, b)| {
                Value::Struct(vec![bytes_of(&a), bytes_of(&b)])
            }),
            Kept::Marks(table) => written(table, |()| Value::Null),
            Kept::Flags(table) => written(table, Value::Bool),
            Kept::Values(table) => written(table, |value| value),
            Kept::Counts(table) => written(table, |count| Value::Int(count as i64)),
            Kept::Accumulators(table, _) => written(table, |a| a.to_value()),
        }
    }

    /// Puts an entry back; None where `value` is none of this table's.
    pub fn load(&self, key: Key, value: Value) -> Option<()> {
        match (self, value) {
            (Kept::Keys(table), Value::Bytes(bytes)) => table.insert(key, Key::stored(&bytes)),
            (Kept::Values(table), value) => table.insert(key, value),
            (Kept::Pairs(table), Value::Struct(pair)) => match pair.as_slice() {
                [Value::Bytes(a), Value::Bytes(b)] => {
                    table.insert(key, (Key::stored(a), Key::stored(b)));
                }
                _ => return None,
            },
            (Kept::Marks(table), Value::Null) => table.insert(key, ()),
            (Kept::Flags(table), Value::Bool(flag)) => table.insert(key, flag),
            (Kept::Counts(table), Value::Int(count)) => {
                table.insert(key, usize::try_from(count).ok()?);
            }
            (Kept::Accumulators(table, empty), value) => {
                table.insert(key, Accumulator::from_value(empty.signature(), &value)?);
            }
            _ => return None,
        }
        Some(())
    }
}

/// The ids of a path, joined into one key.
pub(crate) fn path_key(ids: &[Key]) -> Key {
    ids.iter().fold(Key::empty(), |path, id| path.join(id))
}
