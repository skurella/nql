//! What a log's commits do to the sources of a view: each table's changes as a
//! change of its source's value.

use std::collections::HashMap;

use crate::change::{Change, Entry, Held, Key, ListChange, Rows};
use crate::maintain::SourceChange;
use crate::package::{Names, PackageError, Result, RowChange, TableChange};
use crate::types::element::Kind;
use crate::types::ty::NqlType;
use crate::types::value::Value;

/// How one source's rows are named, and what naming them needs.
pub(super) struct Table {
    /// The source's type.
    ty: NqlType,
    names: Names,
    /// Of a table named by whole rows: how many rows are equal to each.
    equal: HashMap<Key, i64>,
}

impl Table {
    pub fn new(ty: NqlType, names: Names) -> Table {
        Table {
            ty,
            names,
            equal: HashMap::new(),
        }
    }

    /// Takes up the naming of rows where `value`, the source's, left it.
    pub fn resume(&mut self, value: &Held) {
        let (Names::Whole, Held::List(rows)) = (&self.names, value) else {
            return;
        };
        for (id, _, _) in rows.iter() {
            // The id is the whole row's key and a number among equal ones.
            if let Some(whole) = id.untuple().and_then(|parts| parts.into_iter().next()) {
                *self.equal.entry(whole).or_insert(0) += 1;
            }
        }
    }

    /// The value before the first rows: none.
    pub fn empty(&self) -> Held {
        match &self.ty.kind {
            Kind::List(_) => Held::List(Rows::from_keyed([])),
            _ => Held::Value(Value::Null),
        }
    }

    /// Whether `value` is no value of the source: nothing was given where
    /// something has to be.
    pub fn lacks(&self, value: &Held) -> bool {
        value.is_null() && !self.ty.optional
    }

    /// The change of the source's value `change` makes; None: nothing.
    pub fn change(&mut self, change: TableChange) -> Result<Option<SourceChange>> {
        Ok(match change {
            TableChange::Change(Change::Set(value)) => Some(SourceChange::Value(value)),
            TableChange::Change(change) => Some(SourceChange::Change(change)),
            TableChange::Clear => {
                self.equal.clear();
                Some(SourceChange::Value(self.empty()))
            }
            TableChange::Append { rows, .. } => {
                let row_type = self.row_type()?;
                let entries = rows.into_iter().map(|(id, row)| {
                    let value = Held::new(row, row_type);
                    (id, Entry::Insert { place: None, value })
                });
                ListChange::build(entries.collect()).map(SourceChange::Change)
            }
            TableChange::Rows(changes) => self.rows(changes)?.map(SourceChange::Change),
        })
    }

    fn row_type(&self) -> Result<&NqlType> {
        match &self.ty.kind {
            Kind::List(list) => Ok(&list.item),
            _ => Err(PackageError::new("rows of a source that is no list")),
        }
    }

    /// Changes of rows, in order, as one change: each id once.
    fn rows(&mut self, changes: Vec<RowChange>) -> Result<Option<Change>> {
        // Of each id touched: whether it was there before, and what is there now.
        let mut touched: HashMap<Key, (bool, Option<Held>)> = HashMap::new();
        let row_type = self.row_type()?.clone();
        for change in changes {
            let (removed, added) = match change {
                RowChange::Insert(row) => (None, Some(row)),
                RowChange::Delete(row) => (Some(row), None),
                RowChange::Update {
                    before,
                    after,
                    unchanged,
                } => {
                    if !unchanged.is_empty() {
                        return Err(PackageError::new("an update without all fields"));
                    }
                    let before = match (before, &self.names) {
                        (Some(before), _) => before,
                        (None, Names::Fields(_)) => after.clone(),
                        (None, _) => {
                            return Err(PackageError::new(
                                "an update of a table with no key, without the row before",
                            ))
                        }
                    };
                    (Some(before), Some(after))
                }
            };
            if let Some(row) = removed {
                let id = self.id(&row, -1)?;
                touched.entry(id).or_insert((true, None)).1 = None;
            }
            if let Some(row) = added {
                let id = self.id(&row, 1)?;
                let value = Held::new(row, &row_type);
                touched.entry(id).or_insert((false, None)).1 = Some(value);
            }
        }
        let entries = touched.into_iter().filter_map(|(id, (there, now))| {
            let entry = match (there, now) {
                (false, Some(value)) => Entry::Insert { place: None, value },
                (true, Some(value)) => Entry::Update {
                    place: None,
                    change: Some(Change::Set(value)),
                },
                (true, None) => Entry::Remove,
                (false, None) => return None,
            };
            Some((id, entry))
        });
        Ok(ListChange::build(entries.collect()))
    }

    /// The id of the row that comes (`by` 1) or goes (-1).
    fn id(&mut self, row: &Value, by: i64) -> Result<Key> {
        let Value::Struct(values) = row else {
            return Err(PackageError::new("a changed row is no struct"));
        };
        match &self.names {
            Names::Fields(fields) => {
                let record = self.row_type()?.kind.as_struct();
                let record = record.ok_or_else(|| PackageError::new("a keyed row has fields"))?;
                let key = fields.iter().map(|field| {
                    let at = record.field_index(field);
                    let at = at.ok_or_else(|| PackageError(format!("no field '{field}'")))?;
                    Ok(&values[at])
                });
                let key: Vec<Key> = key
                    .map(|value| value.map(Key::of_value))
                    .collect::<Result<_>>()?;
                Ok(match key.as_slice() {
                    [one] => one.clone(),
                    several => Key::tuple(several),
                })
            }
            Names::Whole => {
                let whole = Key::of_value(row);
                let count = self.equal.entry(whole.clone()).or_insert(0);
                // The last of the equal rows is the one that goes.
                let number = if by > 0 { *count } else { *count - 1 };
                *count += by;
                if number < 0 {
                    return Err(PackageError::new("a row that is not there is removed"));
                }
                Ok(Key::tuple(&[whole, Key::of_value(&Value::Int(number))]))
            }
            Names::Given => Err(PackageError::new(
                "changes of rows of a source whose log names them",
            )),
        }
    }
}
