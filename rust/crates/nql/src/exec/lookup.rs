//! Running a `Lookup`: a keyed read, or the list paired with the rows by a hash
//! of the fields compared.

use std::collections::HashMap;
use std::sync::Arc;

use super::{apply_per_row, error_among, Executor};
use crate::error::ExecutionError;
use crate::package::{Key, Request};
use crate::plan::catalog::Conversion;
use crate::plan::lookup::{Lookup, LookupKey, LookupList};
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::types::ty::{list_depth, struct_element, NqlType};
use crate::types::value::{Value, ValueKey};

/// A list by the values of the fields compared.
pub(super) struct Paired {
    rows: Vec<Value>,
    places: HashMap<Vec<ValueKey>, Vec<usize>>,
    /// Where each compared field is in an element.
    at: Vec<usize>,
    /// The elements with an error value in one of them.
    wrong: Vec<usize>,
}

fn converted(value: &Value, conversions: &[Conversion]) -> Value {
    conversions
        .iter()
        .fold(value.clone(), |value, conversion| match value {
            Value::Error(_) | Value::Null => value,
            present => conversion
                .apply(&present)
                .unwrap_or_else(|message| Value::Error(message.into())),
        })
}

/// The value at the key's path of fields inside `value`.
fn at_path(value: &Value, path: &[(String, usize)]) -> Value {
    path.iter()
        .fold(value.clone(), |value, (_, at)| match value {
            Value::Struct(mut fields) => fields.swap_remove(*at),
            // A null or an error value has no fields to read.
            other => other,
        })
}

/// What a value matches by; None for a NaN, which equals nothing, and for a
/// null, which only a condition with `?? false` can meet.
fn form(value: &Value) -> Option<ValueKey> {
    match value {
        Value::Null => None,
        Value::Float(x) if x.is_nan() => None,
        value => Some(ValueKey::matching(value)),
    }
}

/// The values an element compares, converted as the conditions say.
fn fields_of(row: &Value, at: &[usize], keys: &[LookupKey]) -> Vec<Value> {
    keys.iter()
        .zip(at)
        .map(|(key, &at)| match row {
            Value::Struct(fields) => converted(&fields[at], &key.field_conversions),
            other => other.clone(),
        })
        .collect()
}

fn paired(list: &[Value], record: &NqlType, keys: &[LookupKey]) -> Paired {
    let record = struct_element(record);
    let mut paired = Paired {
        rows: list.to_vec(),
        places: HashMap::new(),
        at: keys
            .iter()
            .map(|key| record.field_index(&key.field).expect("a field compared"))
            .collect(),
        wrong: Vec::new(),
    };
    for (place, row) in list.iter().enumerate() {
        let fields = fields_of(row, &paired.at, keys);
        if fields.iter().any(|f| matches!(f, Value::Error(_))) {
            paired.wrong.push(place);
        } else if let Some(form) = fields.iter().map(form).collect::<Option<Vec<_>>>() {
            paired.places.entry(form).or_default().push(place);
        }
    }
    paired
}

/// The error the conditions joined by `and` give for an element with `fields`
/// and a row with `keys`: none where one of them is false, else the first of
/// an operand, in the order written.
fn condition_error(lookup: &[LookupKey], fields: &[Value], keys: &[Value]) -> Option<Value> {
    let mut failed = None;
    for (condition, (field, key)) in lookup.iter().zip(fields.iter().zip(keys)) {
        let operands = match condition.field_first {
            true => [field, key],
            false => [key, field],
        };
        if let Some(error) = error_among(&operands) {
            failed.get_or_insert_with(|| error.clone());
        } else if operands.contains(&&Value::Null) {
            // `false` under `?? false`, else null, which an error outdoes.
            if condition.null_false {
                return None;
            }
        } else if form(field).is_none() || form(field) != form(key) {
            return None;
        }
    }
    failed
}

impl Paired {
    /// The elements for a row with `keys`.
    fn of(&self, lookup: &[LookupKey], keys: &[Value]) -> Value {
        // An error key may fail on any element; a field's error where it is.
        let failing = |place: usize| {
            let fields = fields_of(&self.rows[place], &self.at, lookup);
            condition_error(lookup, &fields, keys)
        };
        let wrong_key = keys.iter().any(|k| matches!(k, Value::Error(_)));
        let failed = match wrong_key {
            true => (0..self.rows.len()).find_map(failing),
            false => self.wrong.iter().copied().find_map(failing),
        };
        if let Some(error) = failed {
            return error;
        }
        let places = keys
            .iter()
            .map(form)
            .collect::<Option<Vec<_>>>()
            .and_then(|form| self.places.get(&form));
        Value::List(
            places
                .into_iter()
                .flatten()
                .map(|&place| self.rows[place].clone())
                .collect(),
        )
    }
}

impl Executor<'_> {
    pub(super) fn lookup(
        &self,
        plan: &Plan,
        id: NodeId,
        lookup: &Lookup,
        values: &[Option<Value>],
    ) -> Result<Value, ExecutionError> {
        let value = |node: NodeId| values[node.index()].as_ref().expect("evaluated");

        // Each key per row of the context, as a lift from its depth gives it.
        let rows = value(lookup.rows);
        let lifted: Vec<Value> = lookup
            .keys
            .iter()
            .map(|key| {
                apply_per_row(key.depth, &[value(key.value), rows], false, &mut |row| {
                    let one = converted(&at_path(row[0], &key.path), &key.value_conversions);
                    apply_per_row(lookup.context - key.depth, &[row[1]], false, &mut |_| {
                        one.clone()
                    })
                })
            })
            .collect();
        let columns: Vec<&Value> = std::iter::once(rows).chain(&lifted).collect();

        if lookup.by_key {
            if let Some(found) = self.lookup_by_key(lookup, &columns, values)? {
                return Ok(found);
            }
        }
        let paired = self.paired_list(plan, id, lookup, values)?;
        Ok(match paired {
            Ok(paired) => apply_per_row(lookup.context, &columns, false, &mut |row| {
                let keys: Vec<Value> = row[1..].iter().map(|k| (*k).clone()).collect();
                paired.of(&lookup.keys, &keys)
            }),
            // The list is itself null or an error, in every row.
            Err(list) => apply_per_row(lookup.context, &columns, false, &mut |_| list.clone()),
        })
    }

    /// The list paired by the fields compared, built once per run where the
    /// list is read from a source; or its value where it is no list.
    fn paired_list(
        &self,
        plan: &Plan,
        id: NodeId,
        lookup: &Lookup,
        values: &[Option<Value>],
    ) -> Result<Result<Arc<Paired>, Value>, ExecutionError> {
        if let Some(paired) = self.reads.borrow().lookups.get(&id) {
            return Ok(Ok(paired.clone()));
        }
        let value = |node: NodeId| values[node.index()].as_ref().expect("evaluated");
        let of_scan = |node: NodeId| matches!(plan.kind(node), NodeKind::Scan { .. });
        let (list, ty, fixed) = match &lookup.list {
            LookupList::Node(node) => {
                let fixed = match plan.kind(*node) {
                    NodeKind::Link { producer, .. } => of_scan(*producer),
                    _ => of_scan(*node),
                };
                (value(*node).clone(), plan.ty(*node).clone(), fixed)
            }
            LookupList::Scan { key } => {
                let source = self.catalog.get_source(key).expect("a source");
                let list = self.scan(source, &Request::default())?;
                (list, source.ty.clone(), true)
            }
            LookupList::Link { producer, link } => {
                let ty = plan.ty(*producer);
                let list = self.link(ty, value(*producer), link, &Request::default())?;
                (list, link.ty.clone(), of_scan(*producer))
            }
        };
        debug_assert_eq!(list_depth(&ty), 1);
        let Value::List(rows) = &list else {
            return Ok(Err(list));
        };
        let paired = Arc::new(paired(rows, &ty, &lookup.keys));
        if fixed {
            self.reads.borrow_mut().lookups.insert(id, paired.clone());
        }
        Ok(Ok(paired))
    }

    /// The rows of each row's keys, asked of the reader in one call; None where
    /// a key is an error value, which only the whole list can answer.
    fn lookup_by_key(
        &self,
        lookup: &Lookup,
        columns: &[&Value],
        values: &[Option<Value>],
    ) -> Result<Option<Value>, ExecutionError> {
        let mut keys: Vec<Key> = Vec::new();
        let mut numbers: HashMap<Vec<ValueKey>, usize> = HashMap::new();
        let mut wrong = false;
        let numbered = apply_per_row(lookup.context, columns, false, &mut |row| {
            if let Some(error) = error_among(&row[1..]) {
                wrong = true;
                return error.clone();
            }
            if row[1..].contains(&&Value::Null) {
                return Value::List(Vec::new());
            }
            let key: Key = row[1..].iter().map(|k| (*k).clone()).collect();
            let number = *numbers
                .entry(key.iter().map(ValueKey::exact).collect())
                .or_insert_with(|| {
                    keys.push(key);
                    keys.len() - 1
                });
            Value::Int(number as i64)
        });
        if wrong {
            return Ok(None);
        }
        let reader = match &lookup.list {
            LookupList::Scan { key } => &self.catalog.get_source(key).expect("a source").reader,
            LookupList::Link { producer, link } => {
                // A producer that is null or an error value has no table.
                let producer = values[producer.index()].as_ref().expect("evaluated");
                if !matches!(producer, Value::Struct(_)) {
                    return Ok(None);
                }
                &link.reader
            }
            LookupList::Node(_) => panic!("a keyed lookup of a node's value"),
        };
        let found = match keys.is_empty() {
            true => Vec::new(),
            false => {
                let mut request = lookup.request.clone();
                request.by = lookup.keys.iter().map(|k| k.field.clone()).collect();
                self.read_rows(reader, &keys, &request)?
            }
        };
        Ok(Some(apply_per_row(
            lookup.context,
            &[&numbered],
            false,
            &mut |row| match row[0] {
                Value::Int(number) => Value::List(found[*number as usize].clone()),
                other => other.clone(),
            },
        )))
    }
}
