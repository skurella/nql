//! A source with a feed, as its log tells it: rows come, change, change their
//! key and go, several at a time; or rows only come.

use std::sync::Arc;
use std::time::Duration;

use nql::change::{Held, Key, Rows};
use nql::maintain::SourceChange;
use nql::package::prelude::*;
use nql::package::{Commit, Commits, Feed, Log, Names, RowChange, TableChange, Wanted};
use nql::types::element::Kind;
use nql::types::ty::{strip, struct_element, NqlType};

use super::{Entry, Mutator, Rng};

/// A log that is never opened: the test gives its commits.
struct Told;

impl Log for Told {
    fn open(&self, _: &[Wanted], _: Option<&Value>, _: &Run) -> Result<Box<dyn Commits>> {
        struct Nothing;
        impl Commits for Nothing {
            fn next(&mut self, _: Duration) -> Result<Commit> {
                Ok(Commit::default())
            }
        }
        Ok(Box::new(Nothing))
    }

    fn describe(&self) -> String {
        "a test's log".to_string()
    }
}

/// The feeds of one log: a table's name and what names its rows.
pub fn log() -> impl Fn(&str, Names) -> Feed {
    let log: Arc<dyn Log> = Arc::new(Told);
    move |table, names| Feed {
        log: log.clone(),
        table: table.to_string(),
        grows: names == Names::Given,
        appends: false,
        names,
    }
}

pub struct Table {
    names: Names,
    row: NqlType,
    /// The rows, each with its id, in id order.
    rows: Vec<(Key, Value)>,
    /// The offset of the next appended row.
    next: usize,
}

impl Table {
    pub fn new(entry: &Entry, feed: Feed) -> Table {
        let row = strip(&entry.ty, 1).clone();
        let Value::List(values) = &entry.value else {
            panic!("a fed source is a list");
        };
        let mut table = Table {
            names: feed.names,
            row,
            rows: Vec::new(),
            next: values.len(),
        };
        for (index, value) in values.iter().enumerate() {
            let id = match table.names {
                Names::Given => Key::index(index),
                _ => table.name(value),
            };
            table.rows.push((id, value.clone()));
        }
        table.sort();
        table
    }

    /// What orders a row, and names it but among equals.
    fn name(&self, row: &Value) -> Key {
        let Names::Fields(fields) = &self.names else {
            return Key::of_value(row);
        };
        let (Kind::Struct(_), Value::Struct(values)) = (&self.row.kind, row) else {
            panic!("{row:?} is not a row");
        };
        let record = struct_element(&self.row);
        let parts: Vec<Key> = fields
            .iter()
            .map(|field| Key::of_value(&values[record.field_index(field).unwrap()]))
            .collect();
        match parts.len() {
            1 => parts[0].clone(),
            _ => Key::tuple(&parts),
        }
    }

    fn sort(&mut self) {
        self.rows.sort_by(|a, b| a.0.cmp(&b.0));
    }

    pub fn value(&self) -> Held {
        let rows = self.rows.iter();
        Held::List(Rows::from_items(
            rows.map(|(_, value)| Held::new(value.clone(), &self.row))
                .collect(),
        ))
    }

    /// The commit that gives the rows there are.
    pub fn start(&self) -> SourceChange {
        SourceChange::Table(match self.names {
            Names::Given => TableChange::Append {
                part: 0,
                rows: self.rows.clone(),
            },
            _ => {
                let rows = self
                    .rows
                    .iter()
                    .map(|(_, row)| RowChange::Insert(row.clone()));
                TableChange::Rows(rows.collect())
            }
        })
    }

    fn fresh(&self, rng: &mut Rng, mutator: &Mutator) -> Value {
        let row = mutator.fresh(rng, &self.row).expect("a row").to_value();
        match row {
            // Small numbers, so that keys are met again.
            Value::Struct(mut fields) => {
                if let Value::Int(_) = fields[0] {
                    fields[0] = Value::Int(rng.below(12) as i64);
                }
                Value::Struct(fields)
            }
            other => other,
        }
    }

    pub fn change(&mut self, rng: &mut Rng, mutator: &Mutator) -> TableChange {
        if self.names == Names::Given {
            let rows: Vec<(Key, Value)> = (0..rng.below(4))
                .map(|_| {
                    self.next += 1;
                    (Key::index(self.next), self.fresh(rng, mutator))
                })
                .collect();
            self.rows.extend(rows.clone());
            return TableChange::Append { part: 0, rows };
        }
        if rng.one_in(25) {
            self.rows.clear();
            return TableChange::Clear;
        }
        let mut changes = Vec::new();
        for _ in 0..1 + rng.below(4) {
            let len = self.rows.len();
            let free = |table: &Table, id: &Key, but: Option<usize>| {
                let found = table.rows.iter().position(|(other, _)| other == id);
                table.names == Names::Whole || found.is_none_or(|at| Some(at) == but)
            };
            match rng.below(6) {
                0 | 1 if len < 9 => {
                    let row = self.fresh(rng, mutator);
                    let id = self.name(&row);
                    if free(self, &id, None) {
                        self.rows.push((id, row.clone()));
                        changes.push(RowChange::Insert(row));
                    }
                }
                2 if len > 0 => {
                    let (_, row) = self.rows.remove(rng.below(len));
                    changes.push(RowChange::Delete(row));
                }
                _ if len > 0 => {
                    let at = rng.below(len);
                    let before = self.rows[at].1.clone();
                    let held = Held::new(before.clone(), &self.row);
                    // Any field may change, a key's too.
                    let after = mutator.change(rng, &held, &self.row, false).to_value();
                    let id = self.name(&after);
                    if free(self, &id, Some(at)) {
                        self.rows[at] = (id, after.clone());
                        let told = self.names == Names::Whole || rng.one_in(2);
                        let renamed = self.name(&before) != self.name(&after);
                        // A log may leave out what is as it was.
                        let mut after = after;
                        let mut unchanged = Vec::new();
                        if let (Value::Struct(old), Value::Struct(new), true) =
                            (&before, &mut after, self.names != Names::Whole)
                        {
                            for (field, (old, new)) in old.iter().zip(new).enumerate() {
                                if old == new && rng.one_in(3) {
                                    *new = Value::Null;
                                    unchanged.push(field);
                                }
                            }
                        }
                        // The key's fields are always there.
                        if unchanged.contains(&0) {
                            unchanged.retain(|&field| field != 0);
                            if let (Value::Struct(old), Value::Struct(new)) = (&before, &mut after)
                            {
                                new[0] = old[0].clone();
                            }
                        }
                        changes.push(RowChange::Update {
                            before: (told || renamed).then_some(before),
                            after,
                            unchanged,
                        });
                    }
                }
                _ => {}
            }
            self.sort();
        }
        TableChange::Rows(changes)
    }
}
