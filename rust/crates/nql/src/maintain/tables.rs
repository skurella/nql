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

    /// The first entry, by key, under `prefix`.
    pub fn first_under(&self, when: When, prefix: &Key) -> Option<(Key, T)> {
        let versions = self.0.borrow();
        let map = match when {
            When::Before => &versions.before,
            When::After => &versions.now,
        };
        let (key, value) = map.range(prefix.clone()..).next()?;
        key.starts_with(prefix)
            .then(|| (key.clone(), value.clone()))
    }

    /// Every entry under `prefix`, in key order.
    pub fn under(&self, when: When, prefix: &Key) -> Vec<(Key, T)> {
        let versions = self.0.borrow();
        let map = match when {
            When::Before => &versions.before,
            When::After => &versions.now,
        };
        map.range(prefix.clone()..)
            .take_while(|(key, _)| key.starts_with(prefix))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect()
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
