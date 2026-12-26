//! What a log says happened to a table's rows, as a change of the source's
//! list: each row by the id its feed names it with.

use std::collections::BTreeMap;

use crate::change::{diff, Change, Entry, Held, Key, ListChange, Rows};
use crate::package::{Names, RowChange, TableChange};
use crate::types::domain::Domain;
use crate::types::element::Kind;
use crate::types::ty::{struct_element, NqlType};
use crate::types::value::{format_literal, Value};

/// The rows of a table as they are read, each at the id the feed names it
/// with.
pub(super) fn named(names: &Names, row: &NqlType, values: Vec<Value>) -> Result<Rows, String> {
    let mut rows = Rows::from_keyed([]);
    for value in values {
        let id = match names {
            Names::Fields(fields) => fields_id(fields, row, &value),
            // Offsets are only known from the log: a place in what was read.
            Names::Given => Key::index(rows.len()),
            Names::Whole => whole_id(row, &value, |id| rows.get(id).is_some()),
        };
        if rows.get(&id).is_some() {
            return Err(format!("two rows of the key {id}"));
        }
        rows.insert(id.clone(), id, Held::new(value, row));
    }
    Ok(rows)
}

/// Whether values of `ty` that are equal in NQL may be written in other ways
/// that tell them apart: for a row that is its own name, 1.0 and 1.00, 0.0 and
/// -0.0 or `{}` and `{"a": null}`. In a key, numbers that are equal are one, as
/// they are to the databases that have keys; only dynamic values are not.
fn told_apart_as_written(ty: &NqlType, in_key: bool) -> bool {
    match &ty.kind {
        Kind::Primitive(p) => match p.domain() {
            Domain::Dynamic => true,
            Domain::Decimal { .. } | Domain::Float { .. } => !in_key,
            _ => false,
        },
        Kind::Struct(record) => {
            let mut fields = record.fields.iter();
            fields.any(|f| told_apart_as_written(&f.ty, in_key))
        }
        Kind::List(list) => told_apart_as_written(&list.item, in_key),
    }
}

/// What begins the written form in an id.
const WRITTEN: char = '\0';

/// One component for a value of `ty`: its key, and where that would take
/// values for one that are not, also its written form.
fn exact_key(ty: &NqlType, value: &Value, in_key: bool) -> Key {
    let key = Key::of_value(value);
    if !told_apart_as_written(ty, in_key) {
        return key;
    }
    let written = Value::Text(format!("{WRITTEN}{value:?}").into());
    Key::tuple(&[key, Key::of_value(&written)])
}

/// The id of a row of `row` that the values of its `fields` name: one
/// component. For a source that reads a table as its log would be followed.
pub fn fields_id(fields: &[String], row: &NqlType, value: &Value) -> Key {
    let record = struct_element(row);
    let Value::Struct(values) = value else {
        panic!("{value:?} is not a row");
    };
    let mut parts: Vec<Key> = fields
        .iter()
        .map(|field| {
            let index = record.field_index(field).expect("a field of the key");
            exact_key(&record.fields[index].ty, &values[index], true)
        })
        .collect();
    match parts.len() {
        1 => parts.pop().expect("one part"),
        _ => Key::tuple(&parts),
    }
}

/// The id of the `number`th of the rows written as `value`.
fn numbered(row: &NqlType, value: &Value, number: usize) -> Key {
    Key::tuple(&[exact_key(row, value, false), Key::index(number)])
}

/// The number of the first of the equals of `value` whose id is not taken.
fn free_number(row: &NqlType, value: &Value, taken: impl Fn(&Key) -> bool) -> usize {
    (0..)
        .find(|number| !taken(&numbered(row, value, *number)))
        .expect("a number is free")
}

/// The id of a row named by itself.
fn whole_id(row: &NqlType, value: &Value, taken: impl Fn(&Key) -> bool) -> Key {
    numbered(row, value, free_number(row, value, taken))
}

/// The rows a batch of changes touched, and what each is now.
struct Batch<'t> {
    rows: &'t Rows,
    now: BTreeMap<Key, Option<Held>>,
    /// Every row there was is gone.
    cleared: bool,
}

impl Batch<'_> {
    fn get(&self, id: &Key) -> Option<&Held> {
        match self.now.get(id) {
            Some(row) => row.as_ref(),
            None if self.cleared => None,
            None => self.rows.get(id),
        }
    }

    fn set(&mut self, id: Key, row: Option<Held>) {
        self.now.insert(id, row);
    }

    fn insert(&mut self, id: Key, row: Held, table: &str) -> Result<(), String> {
        if self.get(&id).is_some() {
            let written = shown(&id);
            return Err(format!(
                "table '{table}': a row of the key {written} is there"
            ));
        }
        self.set(id, Some(row));
        Ok(())
    }

    /// The change from the rows there were.
    fn change(self) -> Option<Change> {
        let mut entries = Vec::new();
        if self.cleared {
            for (id, _, _) in self.rows.iter() {
                if !self.now.contains_key(&id) {
                    entries.push((id, Entry::Remove));
                }
            }
        }
        for (id, now) in self.now {
            let entry = match (self.rows.get(&id), now) {
                (None, None) => continue,
                (Some(_), None) => Entry::Remove,
                (None, Some(value)) => Entry::Insert { place: None, value },
                (Some(old), Some(new)) => Entry::Update {
                    place: None,
                    change: diff(old, &new),
                },
            };
            entries.push((id, entry));
        }
        ListChange::build(entries)
    }
}

/// The values of an id, without the written forms it holds.
fn shown(id: &Key) -> String {
    fn written(value: &Value) -> Option<String> {
        match value {
            Value::Text(text) if text.starts_with(WRITTEN) => None,
            Value::Struct(parts) => {
                let parts: Vec<String> = parts.iter().filter_map(written).collect();
                Some(parts.join(", "))
            }
            value => Some(format_literal(value)),
        }
    }
    let values: Vec<String> = id.decode().iter().filter_map(written).collect();
    values.join(", ")
}

/// The change of the list `value` that `change` of the table `feed` makes,
/// rows being of the type `row`. Appends bring their ids and look at no row
/// there is.
pub(super) fn row_changes(
    value: &Held,
    feed: Option<(&str, &Names)>,
    row: &NqlType,
    change: TableChange,
) -> Result<Option<Change>, String> {
    if let TableChange::Append { rows, .. } = change {
        let entries = rows.into_iter().map(|(id, value)| {
            let value = Held::new(value, row);
            (id, Entry::Insert { place: None, value })
        });
        return Ok(ListChange::build(entries.collect()));
    }
    let Held::List(rows) = value else {
        return Err("rows of what is not a list".to_string());
    };
    let mut batch = Batch {
        rows,
        now: BTreeMap::new(),
        cleared: false,
    };
    let changes = match change {
        TableChange::Clear => {
            batch.cleared = true;
            Vec::new()
        }
        TableChange::Rows(changes) => changes,
        TableChange::Append { .. } | TableChange::Change(_) => unreachable!("handled before"),
    };
    if changes.is_empty() {
        return Ok(batch.change());
    }
    let Some((table, names)) = feed else {
        return Err("row changes of a source without a feed".to_string());
    };
    for change in changes {
        match names {
            Names::Fields(fields) => keyed(&mut batch, table, fields, row, change)?,
            Names::Whole => whole(&mut batch, table, row, change)?,
            Names::Given => {
                return Err(format!("table '{table}': rows of a log that gives its ids"))
            }
        }
    }
    Ok(batch.change())
}

/// One change of a row that its key's values name.
fn keyed(
    batch: &mut Batch,
    table: &str,
    fields: &[String],
    row: &NqlType,
    change: RowChange,
) -> Result<(), String> {
    let id = |value: &Value| fields_id(fields, row, value);
    let gone = |id: &Key| format!("table '{table}': no row of the key {}", shown(id));
    match change {
        RowChange::Insert(value) => {
            batch.insert(id(&value), Held::new(value, row), table)?;
        }
        RowChange::Update {
            before,
            after,
            unchanged,
        } => {
            let old = id(before.as_ref().unwrap_or(&after));
            let Some(kept) = batch.get(&old) else {
                return Err(gone(&old));
            };
            let after = carried(kept, after, &unchanged);
            let new = id(&after);
            if new != old {
                batch.set(old, None);
                batch.insert(new, Held::new(after, row), table)?;
            } else {
                batch.set(new, Some(Held::new(after, row)));
            }
        }
        RowChange::Delete(value) => {
            let id = id(&value);
            if batch.get(&id).is_none() {
                return Err(gone(&id));
            }
            batch.set(id, None);
        }
        RowChange::Put {
            before,
            after,
            unchanged,
        } => {
            let new = id(&after);
            let old = before.as_ref().map(&id).filter(|old| *old != new);
            // What was not sent is as the row of either name has it.
            let moved = old.as_ref().and_then(|old| batch.get(old));
            let kept = moved.or_else(|| batch.get(&new));
            let after = match kept {
                Some(kept) => carried(kept, after, &unchanged),
                None => unsent(after, &unchanged),
            };
            if let Some(old) = old {
                batch.set(old, None);
            }
            batch.set(new, Some(Held::new(after, row)));
        }
        RowChange::Discard(value) => batch.set(id(&value), None),
    }
    Ok(())
}

/// `after` with the fields the log did not send as the kept row has them.
fn carried(kept: &Held, after: Value, unchanged: &[usize]) -> Value {
    if unchanged.is_empty() {
        return after;
    }
    let (Held::Struct(kept), Value::Struct(mut values)) = (kept, after) else {
        panic!("an update of what is not a row");
    };
    for &field in unchanged {
        values[field] = kept[field].to_value();
    }
    Value::Struct(values)
}

/// `after` with an error value in each field that was not sent and that no row
/// has.
fn unsent(after: Value, unchanged: &[usize]) -> Value {
    if unchanged.is_empty() {
        return after;
    }
    let Value::Struct(mut values) = after else {
        panic!("a row is a struct");
    };
    for &field in unchanged {
        values[field] = Value::Error("not sent by the source".into());
    }
    Value::Struct(values)
}

/// One change of a row that is its own name.
fn whole(batch: &mut Batch, table: &str, row: &NqlType, change: RowChange) -> Result<(), String> {
    // The last of the equals of a row goes, and the next one comes after them.
    let last = |batch: &Batch, value: &Value| {
        let next = free_number(row, value, |id| batch.get(id).is_some());
        Some(numbered(row, value, next.checked_sub(1)?))
    };
    let missing = || format!("table '{table}': no such row to take");
    let (old, new, unchanged) = match change {
        RowChange::Insert(value) => (None, Some(value), Vec::new()),
        RowChange::Delete(value) => (Some(value), None, Vec::new()),
        RowChange::Update {
            before,
            after,
            unchanged,
        } => {
            let before = before.ok_or_else(|| {
                format!("table '{table}': an update without the row before, and no key")
            })?;
            (Some(before), Some(after), unchanged)
        }
        RowChange::Put { .. } | RowChange::Discard(_) => {
            return Err(format!(
                "table '{table}': a log that puts rows names them by fields"
            ))
        }
    };
    let mut kept = None;
    if let Some(old) = old {
        let id = last(batch, &old).ok_or_else(missing)?;
        kept = batch.get(&id).cloned();
        batch.set(id, None);
    }
    if let Some(new) = new {
        let new = match &kept {
            Some(kept) => carried(kept, new, &unchanged),
            None => new,
        };
        let id = whole_id(row, &new, |id| batch.get(id).is_some());
        batch.set(id, Some(Held::new(new, row)));
    }
    Ok(())
}
