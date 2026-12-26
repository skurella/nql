//! `Rows`: the elements of a list, each with an id that names it and a place
//! that orders it.

use std::fmt;
use std::sync::Arc;

use imbl::OrdMap;

use super::held::Held;
use super::key::Key;

/// Elements by place, found by id. A clone is O(1), and a changed copy shares
/// what did not change. No two elements have one id or one place.
#[derive(Clone)]
pub struct Rows(Form);

#[derive(Clone)]
enum Form {
    /// Ids and places are the indexes.
    Indexed(Arc<[Held]>),
    Keyed(Keyed),
}

#[derive(Clone)]
struct Keyed {
    /// By place.
    rows: OrdMap<Key, Row>,
    /// The place of each id that is not at its own.
    moved: OrdMap<Key, Key>,
}

#[derive(Clone, PartialEq)]
struct Row {
    id: Key,
    value: Held,
}

impl Keyed {
    fn place_of(&self, id: &Key) -> Option<(Key, &Row)> {
        let place = self.moved.get(id).unwrap_or(id);
        let row = self.rows.get(place)?;
        (row.id == *id).then(|| (place.clone(), row))
    }
}

impl Default for Rows {
    fn default() -> Rows {
        Rows::new()
    }
}

impl Rows {
    pub fn new() -> Rows {
        Rows::from_items(Vec::new())
    }

    /// Elements whose ids and places are their indexes.
    pub fn from_items(items: Vec<Held>) -> Rows {
        Rows(Form::Indexed(items.into()))
    }

    /// Elements of an id, a place and a value, in any order.
    pub fn from_keyed(elements: impl IntoIterator<Item = (Key, Key, Held)>) -> Rows {
        let mut rows = Rows(Form::Keyed(Keyed {
            rows: OrdMap::new(),
            moved: OrdMap::new(),
        }));
        for (id, place, value) in elements {
            rows.insert(id, place, value);
        }
        rows
    }

    pub fn len(&self) -> usize {
        match &self.0 {
            Form::Indexed(items) => items.len(),
            Form::Keyed(keyed) => keyed.rows.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn get(&self, id: &Key) -> Option<&Held> {
        match &self.0 {
            Form::Indexed(items) => items.get(id.as_index()?),
            Form::Keyed(keyed) => keyed.place_of(id).map(|(_, row)| &row.value),
        }
    }

    /// Where the element of `id` is.
    pub fn place(&self, id: &Key) -> Option<Key> {
        match &self.0 {
            Form::Indexed(items) => (id.as_index()? < items.len()).then(|| id.clone()),
            Form::Keyed(keyed) => keyed.place_of(id).map(|(place, _)| place),
        }
    }

    /// The id of the element at `place`.
    pub fn occupant(&self, place: &Key) -> Option<Key> {
        match &self.0 {
            Form::Indexed(items) => (place.as_index()? < items.len()).then(|| place.clone()),
            Form::Keyed(keyed) => keyed.rows.get(place).map(|row| row.id.clone()),
        }
    }

    /// The elements as (id, place, value), in place order.
    pub fn iter(&self) -> Box<dyn DoubleEndedIterator<Item = (Key, Key, &Held)> + '_> {
        match &self.0 {
            Form::Indexed(items) => Box::new(items.iter().enumerate().map(|(index, value)| {
                let key = Key::index(index);
                (key.clone(), key, value)
            })),
            Form::Keyed(keyed) => Box::new(
                keyed
                    .rows
                    .iter()
                    .map(|(place, row)| (row.id.clone(), place.clone(), &row.value)),
            ),
        }
    }

    /// The values, in place order.
    pub fn values(&self) -> Box<dyn DoubleEndedIterator<Item = &Held> + '_> {
        match &self.0 {
            Form::Indexed(items) => Box::new(items.iter()),
            Form::Keyed(keyed) => Box::new(keyed.rows.iter().map(|(_, row)| &row.value)),
        }
    }

    /// The first element by place, as (id, place, value).
    pub fn first(&self) -> Option<(Key, Key, &Held)> {
        self.iter().next()
    }

    /// The last element by place.
    pub fn last(&self) -> Option<(Key, Key, &Held)> {
        self.iter().next_back()
    }

    /// Adds an element. Panics where the id or the place is taken.
    pub fn insert(&mut self, id: Key, place: Key, value: Held) {
        let keyed = self.keyed();
        assert!(keyed.place_of(&id).is_none(), "two elements of the id {id}");
        if place != id {
            keyed.moved.insert(id.clone(), place.clone());
        }
        let taken = keyed.rows.insert(place.clone(), Row { id, value });
        assert!(taken.is_none(), "two elements at the place {place}");
    }

    /// Takes an element out, giving its place and value.
    pub fn remove(&mut self, id: &Key) -> Option<(Key, Held)> {
        self.get(id)?;
        let keyed = self.keyed();
        let place = keyed.moved.remove(id).unwrap_or_else(|| id.clone());
        let row = keyed.rows.remove(&place).expect("the element is there");
        Some((place, row.value))
    }

    /// Gives an element a new value where it is, giving the old one.
    pub fn replace(&mut self, id: &Key, value: Held) -> Option<Held> {
        let place = self.place(id)?;
        let row = Row {
            id: id.clone(),
            value,
        };
        let old = self.keyed().rows.insert(place, row);
        old.map(|row| row.value)
    }

    /// Whether the two are the same allocation, so that nothing differs.
    pub(super) fn ptr_eq(&self, other: &Rows) -> bool {
        match (&self.0, &other.0) {
            (Form::Indexed(a), Form::Indexed(b)) => Arc::ptr_eq(a, b),
            (Form::Keyed(a), Form::Keyed(b)) => a.rows.ptr_eq(&b.rows),
            _ => false,
        }
    }

    /// Whether the ids and places are the indexes.
    pub(crate) fn is_indexed(&self) -> bool {
        matches!(self.0, Form::Indexed(_))
    }

    /// The values of an indexed list.
    pub(super) fn indexed(&self) -> Option<&[Held]> {
        match &self.0 {
            Form::Indexed(items) => Some(items),
            Form::Keyed(_) => None,
        }
    }

    /// The elements of two keyed lists that are not in both alike, as (id,
    /// place, value) on each side; what the two share is skipped. None where
    /// either is indexed.
    pub(super) fn keyed_differences<'a>(&'a self, other: &'a Rows) -> Option<Differences<'a>> {
        let (Form::Keyed(old), Form::Keyed(new)) = (&self.0, &other.0) else {
            return None;
        };
        let mut differences = Differences::default();
        for item in old.rows.diff(&new.rows) {
            use imbl::ordmap::DiffItem;
            let (removed, added) = match item {
                DiffItem::Add(place, row) => (None, Some((place, row))),
                DiffItem::Remove(place, row) => (Some((place, row)), None),
                DiffItem::Update { old, new } => (Some(old), Some(new)),
            };
            differences
                .old
                .extend(removed.map(|(place, row)| (row.id.clone(), place.clone(), &row.value)));
            differences
                .new
                .extend(added.map(|(place, row)| (row.id.clone(), place.clone(), &row.value)));
        }
        Some(differences)
    }

    /// The keyed form, which an indexed list is turned into.
    fn keyed(&mut self) -> &mut Keyed {
        if let Form::Indexed(items) = &self.0 {
            let rows = items
                .iter()
                .enumerate()
                .map(|(index, value)| {
                    let id = Key::index(index);
                    let row = Row {
                        id: id.clone(),
                        value: value.clone(),
                    };
                    (id, row)
                })
                .collect();
            self.0 = Form::Keyed(Keyed {
                rows,
                moved: OrdMap::new(),
            });
        }
        match &mut self.0 {
            Form::Keyed(keyed) => keyed,
            Form::Indexed(_) => unreachable!("turned into the keyed form"),
        }
    }
}

/// The elements on each side of two lists that differ.
#[derive(Default)]
pub(super) struct Differences<'a> {
    pub(super) old: Vec<(Key, Key, &'a Held)>,
    pub(super) new: Vec<(Key, Key, &'a Held)>,
}

/// The same ids at the same places with equal values.
impl PartialEq for Rows {
    fn eq(&self, other: &Rows) -> bool {
        if self.ptr_eq(other) {
            return true;
        }
        if self.len() != other.len() {
            return false;
        }
        match (&self.0, &other.0) {
            (Form::Indexed(a), Form::Indexed(b)) => a == b,
            (Form::Keyed(a), Form::Keyed(b)) => a.rows == b.rows,
            _ => self.iter().eq(other.iter()),
        }
    }
}

impl fmt::Debug for Rows {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}
