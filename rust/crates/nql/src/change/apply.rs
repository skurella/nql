//! Applying a change to a value, and the change that takes it back.

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use super::held::{by_key, Held};
use super::key::Key;
use super::rows::Rows;
use super::{Change, Entry, ListChange};
use crate::types::value::{Object, Value};

/// One step of the way into a value.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Step {
    Field(u32),
    Key(Arc<str>),
    Id(Key),
}

/// Why a change does not apply to a value: what, and where.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mismatch {
    /// The way to the value the change does not fit, outermost first.
    pub path: Vec<Step>,
    pub what: &'static str,
}

impl Mismatch {
    fn new(what: &'static str) -> Mismatch {
        Mismatch {
            path: Vec::new(),
            what,
        }
    }

    fn at(step: Step, what: &'static str) -> Mismatch {
        Mismatch::new(what).within(step)
    }

    /// This, found at `step` of an outer value.
    fn within(mut self, step: Step) -> Mismatch {
        self.path.insert(0, step);
        self
    }
}

impl fmt::Display for Mismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.what)?;
        for (index, step) in self.path.iter().enumerate() {
            f.write_str(if index == 0 { " at " } else { "" })?;
            match step {
                Step::Field(field) => write!(f, ".{field}")?,
                Step::Key(key) => write!(f, ".{key}")?,
                Step::Id(id) => write!(f, "[{id}]")?,
            }
        }
        Ok(())
    }
}

impl std::error::Error for Mismatch {}

/// The value after the change. What the change does not touch is shared.
pub fn apply(value: &Held, change: &Change) -> Result<Held, Mismatch> {
    match change {
        Change::Set(new) => Ok(new.clone()),
        Change::Struct(changes) => {
            let Held::Struct(fields) = value else {
                return Err(Mismatch::new("a struct change of a non-struct"));
            };
            let mut fields = fields.to_vec();
            for (index, change) in changes {
                let step = Step::Field(*index);
                let Some(field) = fields.get_mut(*index as usize) else {
                    return Err(Mismatch::at(step, "no such field"));
                };
                *field = apply(field, change).map_err(|mismatch| mismatch.within(step))?;
            }
            Ok(Held::Struct(fields.into()))
        }
        Change::Object(entries) => {
            let Held::Value(Value::Object(object)) = value else {
                return Err(Mismatch::new("an object change of a non-object"));
            };
            let object = apply_object(object, entries)?;
            Ok(Held::Value(Value::Object(Arc::new(object))))
        }
        Change::List(list) => {
            let Held::List(rows) = value else {
                return Err(Mismatch::new("a list change of a non-list"));
            };
            apply_list(rows, list).map(Held::List)
        }
    }
}

/// The keys that stay keep their order; new ones come last.
fn apply_object(
    object: &Object,
    entries: &[(Arc<str>, Option<Change>)],
) -> Result<Object, Mismatch> {
    let mut slots: Vec<(Arc<str>, Option<Value>)> = object
        .iter()
        .map(|(key, value)| (Arc::from(key), Some(value.clone())))
        .collect();
    let places: HashMap<Arc<str>, usize> =
        slots.iter().map(|(key, _)| key.clone()).zip(0..).collect();
    for (key, change) in entries {
        let step = || Step::Key(key.clone());
        match (places.get(key), change) {
            (Some(&place), Some(change)) => {
                let old = Held::Value(slots[place].1.take().expect("each key once"));
                let new = apply(&old, change).map_err(|mismatch| mismatch.within(step()))?;
                slots[place].1 = Some(new.to_value());
            }
            (Some(&place), None) => slots[place].1 = None,
            (None, Some(Change::Set(new))) => slots.push((key.clone(), Some(new.to_value()))),
            (None, Some(_)) => return Err(Mismatch::at(step(), "no such key")),
            (None, None) => {}
        }
    }
    let kept = slots
        .into_iter()
        .filter_map(|(key, value)| Some((key, value?)));
    Ok(Object::from_pairs(kept))
}

fn apply_list(rows: &Rows, list: &ListChange) -> Result<Rows, Mismatch> {
    let mut rows = rows.clone();
    // What goes to a place, once every element that leaves one has left.
    let mut placed: Vec<(&Key, &Key, Held)> = Vec::new();
    for (id, entry) in list.entries() {
        let missing = || Mismatch::at(Step::Id(id.clone()), "no element of this id");
        match entry {
            Entry::Insert { place, value } => {
                if rows.get(id).is_some() {
                    let what = "an insert of an id that is there";
                    return Err(Mismatch::at(Step::Id(id.clone()), what));
                }
                placed.push((id, place.as_ref().unwrap_or(id), value.clone()));
            }
            Entry::Remove => {
                rows.remove(id).ok_or_else(missing)?;
            }
            Entry::Update { place, change } => {
                let old = rows.get(id).ok_or_else(missing)?;
                let new = match change {
                    Some(change) => apply(old, change)
                        .map_err(|mismatch| mismatch.within(Step::Id(id.clone())))?,
                    None => old.clone(),
                };
                match place {
                    Some(place) => {
                        rows.remove(id);
                        placed.push((id, place, new));
                    }
                    None => {
                        rows.replace(id, new);
                    }
                }
            }
        }
    }
    for (id, place, value) in placed {
        if rows.occupant(place).is_some() {
            return Err(Mismatch::at(Step::Id(id.clone()), "its place is taken"));
        }
        rows.insert(id.clone(), place.clone(), value);
    }
    Ok(rows)
}

impl Change {
    /// The change that takes `before` with this change back to `before`; None
    /// where this change does nothing. Panics where it does not apply.
    pub fn inverse(&self, before: &Held) -> Option<Change> {
        match self {
            Change::Set(_) => Some(Change::Set(before.clone())),
            Change::Struct(fields) => Change::fields(
                fields
                    .iter()
                    .filter_map(|(index, change)| {
                        let inverse = change.inverse(before.field(*index as usize))?;
                        Some((*index, inverse))
                    })
                    .collect(),
            ),
            Change::Object(entries) => {
                let Held::Value(Value::Object(object)) = before else {
                    panic!("an object change of {before:?}");
                };
                let old = by_key(object);
                Change::object(
                    entries
                        .iter()
                        .filter_map(|(key, change)| {
                            let old = old.get(&**key).map(|&v| Held::Value(v.clone()));
                            let inverse = match (old, change) {
                                (Some(old), Some(change)) => Some(change.inverse(&old)?),
                                (Some(old), None) => Some(Change::Set(old)),
                                (None, Some(_)) => None,
                                (None, None) => return None,
                            };
                            Some((key.clone(), inverse))
                        })
                        .collect(),
                )
            }
            Change::List(list) => {
                let Held::List(rows) = before else {
                    panic!("a list change of {before:?}");
                };
                ListChange::build(
                    list.entries()
                        .iter()
                        .map(|(id, entry)| (id.clone(), inverse_entry(entry, id, rows)))
                        .collect(),
                )
            }
        }
    }
}

fn inverse_entry(entry: &Entry, id: &Key, before: &Rows) -> Entry {
    let old = || before.get(id).expect("the element was there");
    let old_place = || before.place(id).expect("the element was there");
    match entry {
        Entry::Insert { .. } => Entry::Remove,
        Entry::Remove => Entry::Insert {
            place: Some(old_place()),
            value: old().clone(),
        },
        Entry::Update { place, change } => Entry::Update {
            place: place.as_ref().map(|_| old_place()),
            change: change.as_ref().and_then(|change| change.inverse(old())),
        },
    }
}
