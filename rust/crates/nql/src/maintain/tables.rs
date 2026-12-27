//! What a rule keeps between steps: ordered maps whose version from the
//! step's start stays readable.

use std::cell::RefCell;
use std::collections::BTreeSet;

use imbl::OrdMap;

use crate::change::bytes::{decode, encode, Reader};
use crate::change::{Held, Key};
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

    /// The last entry from `first` to `last`, both included.
    pub fn last_between(&self, when: When, first: &Key, last: &Key) -> Option<(Key, T)> {
        self.read(when, |map| {
            let mut found = map.range(first.clone()..=last.clone());
            found
                .next_back()
                .map(|(key, value)| (key.clone(), value.clone()))
        })
    }

    /// The first entry from `first` to `last`, both included.
    pub fn first_between(&self, when: When, first: &Key, last: &Key) -> Option<(Key, T)> {
        self.read(when, |map| {
            let mut found = map.range(first.clone()..=last.clone());
            found
                .next()
                .map(|(key, value)| (key.clone(), value.clone()))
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

    /// Drops every entry, in both versions.
    pub fn clear(&self) {
        let mut versions = self.0.borrow_mut();
        let gone: Vec<Key> = versions.now.keys().cloned().collect();
        if let Some(noted) = &mut versions.noted {
            noted.touched.extend(gone);
        }
        versions.before = OrdMap::new();
        versions.now = OrdMap::new();
    }

    /// The entries it keeps now, and about how many bytes they are.
    pub fn kept(&self) -> Kept
    where
        T: Size,
    {
        let versions = self.0.borrow();
        let entries = versions.now.iter();
        entries
            .map(|(key, value)| Kept {
                entries: 1,
                bytes: key.bytes() + value.bytes(),
            })
            .fold(Kept::default(), |sum, one| sum + one)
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
pub(crate) enum Saved<'t> {
    Keys(&'t Table<Key>),
    Values(&'t Table<Value>),
    Counts(&'t Table<usize>),
    /// Two keys: a row's id and place.
    Pairs(&'t Table<(Key, Key)>),
    /// Keys alone.
    Marks(&'t Table<()>),
    Flags(&'t Table<bool>),
    /// A key and a value with its ids.
    Helds(&'t Table<(Key, Held)>),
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

impl Saved<'_> {
    pub fn note(&self) {
        match self {
            Saved::Keys(table) => table.note(),
            Saved::Values(table) => table.note(),
            Saved::Counts(table) => table.note(),
            Saved::Pairs(table) => table.note(),
            Saved::Marks(table) => table.note(),
            Saved::Flags(table) => table.note(),
            Saved::Helds(table) => table.note(),
            Saved::Accumulators(table, _) => table.note(),
        }
    }

    pub fn changes(&self) -> Entries {
        match self {
            Saved::Keys(table) => written(table, |key| bytes_of(&key)),
            Saved::Pairs(table) => written(table, |(a, b)| {
                Value::Struct(vec![bytes_of(&a), bytes_of(&b)])
            }),
            Saved::Marks(table) => written(table, |()| Value::Null),
            Saved::Flags(table) => written(table, Value::Bool),
            Saved::Helds(table) => written(table, |(key, held)| {
                let held = encode(|w| w.held(&held));
                Value::Struct(vec![bytes_of(&key), Value::Bytes(held.into())])
            }),
            Saved::Values(table) => written(table, |value| value),
            Saved::Counts(table) => written(table, |count| Value::Int(count as i64)),
            Saved::Accumulators(table, _) => written(table, |a| a.to_value()),
        }
    }

    /// Drops every entry under `prefix`, a row of `K`, without a change.
    pub fn forget(&self, prefix: &Key) {
        match self {
            Saved::Keys(table) => table.remove_under(prefix),
            Saved::Values(table) => table.remove_under(prefix),
            Saved::Counts(table) => table.remove_under(prefix),
            Saved::Pairs(table) => table.remove_under(prefix),
            Saved::Marks(table) => table.remove_under(prefix),
            Saved::Flags(table) => table.remove_under(prefix),
            Saved::Helds(table) => table.remove_under(prefix),
            Saved::Accumulators(table, _) => table.remove_under(prefix),
        }
    }

    /// Puts an entry back; None where `value` is none of this table's.
    pub fn load(&self, key: Key, value: Value) -> Option<()> {
        match (self, value) {
            (Saved::Keys(table), Value::Bytes(bytes)) => table.insert(key, Key::stored(&bytes)),
            (Saved::Values(table), value) => table.insert(key, value),
            (Saved::Pairs(table), Value::Struct(pair)) => match pair.as_slice() {
                [Value::Bytes(a), Value::Bytes(b)] => {
                    table.insert(key, (Key::stored(a), Key::stored(b)));
                }
                _ => return None,
            },
            (Saved::Marks(table), Value::Null) => table.insert(key, ()),
            (Saved::Flags(table), Value::Bool(flag)) => table.insert(key, flag),
            (Saved::Helds(table), Value::Struct(pair)) => match pair.as_slice() {
                [Value::Bytes(of), Value::Bytes(held)] => {
                    let held = decode(held, Reader::held)?;
                    table.insert(key, (Key::stored(of), held));
                }
                _ => return None,
            },
            (Saved::Counts(table), Value::Int(count)) => {
                table.insert(key, usize::try_from(count).ok()?);
            }
            (Saved::Accumulators(table, empty), value) => {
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

/// How much is kept.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Kept {
    pub entries: usize,
    /// About the memory of the entries: their keys and values, without what
    /// holds them.
    pub bytes: usize,
}

impl std::ops::Add for Kept {
    type Output = Kept;

    fn add(self, other: Kept) -> Kept {
        Kept {
            entries: self.entries + other.entries,
            bytes: self.bytes + other.bytes,
        }
    }
}

/// About how many bytes a value takes.
pub(crate) trait Size {
    fn bytes(&self) -> usize;
}

impl Size for Key {
    fn bytes(&self) -> usize {
        size_of::<Key>() + self.as_bytes().len()
    }
}

impl Size for usize {
    fn bytes(&self) -> usize {
        size_of::<usize>()
    }
}

impl Size for Value {
    fn bytes(&self) -> usize {
        let inside = match self {
            Value::Text(text) => text.len(),
            Value::Bytes(bytes) => bytes.len(),
            Value::Error(message) => message.len(),
            Value::Struct(values) | Value::List(values) => values.iter().map(Size::bytes).sum(),
            Value::Object(object) => object
                .iter()
                .map(|(key, value)| key.len() + value.bytes())
                .sum(),
            _ => 0,
        };
        size_of::<Value>() + inside
    }
}

impl Size for Held {
    fn bytes(&self) -> usize {
        match self {
            Held::Value(value) => value.bytes(),
            Held::Struct(fields) => fields.iter().map(Size::bytes).sum(),
            Held::List(rows) => rows.values().map(Size::bytes).sum(),
        }
    }
}

impl Size for () {
    fn bytes(&self) -> usize {
        0
    }
}

impl Size for bool {
    fn bytes(&self) -> usize {
        size_of::<bool>()
    }
}

impl Size for (Key, Key) {
    fn bytes(&self) -> usize {
        self.0.bytes() + self.1.bytes()
    }
}

impl Size for (Key, Held) {
    fn bytes(&self) -> usize {
        self.0.bytes() + self.1.bytes()
    }
}

impl Size for Accumulator {
    fn bytes(&self) -> usize {
        size_of::<Accumulator>()
    }
}
