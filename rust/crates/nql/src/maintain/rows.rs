//! What a log says happened to a table's rows, as a change of the source's
//! list: each row by the id its feed names it with.

use std::collections::BTreeMap;

use crate::change::{diff, Change, Entry, Held, Key, ListChange, Rows};
use crate::package::{Names, RowChange, TableChange};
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
            Names::Whole => whole_id(&value, |id| rows.get(id).is_some()),
        };
        if rows.get(&id).is_some() {
            return Err(format!("two rows of the key {id}"));
        }
        rows.insert(id.clone(), id, Held::new(value, row));
    }
    Ok(rows)
}

/// The id of a row named by the values of its `fields`: one component.
fn fields_id(fields: &[String], row: &NqlType, value: &Value) -> Key {
    let record = struct_element(row);
    let Value::Struct(values) = value else {
        panic!("{value:?} is not a row");
    };
    let mut parts: Vec<Key> = fields
        .iter()
        .map(|field| {
            let index = record.field_index(field).expect("a field of the key");
            Key::of_value(&values[index])
        })
        .collect();
    match parts.len() {
        1 => parts.pop().expect("one part"),
        _ => Key::tuple(&parts),
    }
}

/// The id of a row named by itself: the first of its equals' ids that is not
/// taken.
fn whole_id(value: &Value, taken: impl Fn(&Key) -> bool) -> Key {
    let row = Key::of_value(value);
    (0..)
        .map(|number| Key::tuple(&[row.clone(), Key::index(number)]))
        .find(|id| !taken(id))
        .expect("a number is free")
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

fn shown(id: &Key) -> String {
    let values = id.decode();
    let written: Vec<String> = values
        .iter()
        .map(|value| match value {
            Value::Struct(parts) => {
                let parts: Vec<String> = parts.iter().map(format_literal).collect();
                parts.join(", ")
            }
            value => format_literal(value),
        })
        .collect();
    written.join(", ")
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

/// One change of a row that is its own name.
fn whole(batch: &mut Batch, table: &str, row: &NqlType, change: RowChange) -> Result<(), String> {
    // The last of the equals of a row goes, and the next one comes after them.
    let last = |batch: &Batch, value: &Value| {
        let next = whole_id(value, |id| batch.get(id).is_some());
        let number = next.parts()[1].as_index().expect("a number");
        let number = number.checked_sub(1)?;
        Some(Key::tuple(&[Key::of_value(value), Key::index(number)]))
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
        let id = whole_id(&new, |id| batch.get(id).is_some());
        batch.set(id, Some(Held::new(new, row)));
    }
    Ok(())
}
