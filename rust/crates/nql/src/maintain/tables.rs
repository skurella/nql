//! What a rule keeps between steps: ordered maps whose version from the
//! step's start stays readable.

use std::cell::RefCell;

use imbl::OrdMap;

use crate::change::Key;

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
}

impl<T: Clone> Default for Table<T> {
    fn default() -> Table<T> {
        Table(RefCell::new(Versions {
            before: OrdMap::new(),
            now: OrdMap::new(),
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
        self.0.borrow_mut().now.insert(key, value);
    }

    pub fn remove(&self, key: &Key) {
        self.0.borrow_mut().now.remove(key);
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

/// The ids of a path, joined into one key.
pub(crate) fn path_key(ids: &[Key]) -> Key {
    ids.iter().fold(Key::empty(), |path, id| path.join(id))
}
