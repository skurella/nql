//! Reading sources and links through their readers.

use std::collections::HashMap;
use std::sync::Arc;

use super::{apply_per_row, Executor};
use crate::error::ExecutionError;
use crate::package::{Accept, Aggregation, Key, LinkDef, Reader, Request, Source};
use crate::plan::keys;
use crate::plan::node::NodeId;
use crate::types::element::{Kind, PrimitiveType, StructType};
use crate::types::ty::{list_depth, struct_element, NqlType};
use crate::types::value::{format_literal, Value, ValueKey};

/// The rows of a relational link's target, by the values of its `to` fields.
type Index = HashMap<Vec<ValueKey>, Vec<Value>>;

/// An index's reader, fields, and which of them are compared as floats.
type IndexKey = (usize, Vec<String>, Vec<bool>);

/// What one run has read whole, by the reader's address; the reader is kept, so
/// that no other one takes its address.
#[derive(Default)]
pub(super) struct ReadCache {
    whole: HashMap<usize, (Arc<dyn Reader>, Value)>,
    indexes: HashMap<IndexKey, Arc<Index>>,
    /// The errors that links made for rows that are missing.
    missing: Vec<Arc<str>>,
    /// The paired lists of lookups, by their node.
    pub(super) lookups: HashMap<NodeId, Arc<super::lookup::Paired>>,
}

pub(crate) fn address(reader: &Arc<dyn Reader>) -> usize {
    Arc::as_ptr(reader).cast::<u8>() as usize
}

impl Executor<'_> {
    /// Whether `message` is an error a link made, not one that was read.
    pub(super) fn made_by_links(&self, message: &Arc<str>) -> bool {
        let reads = self.reads.borrow();
        reads.missing.iter().any(|made| Arc::ptr_eq(made, message))
    }

    /// The value of a scan: the source's rows as its type says, or what
    /// `request` asks of them.
    pub(crate) fn scan(&self, source: &Source, request: &Request) -> Result<Value, ExecutionError> {
        if request.is_empty() {
            return self.read_whole(source);
        }
        let rows = self.read_rows(&source.reader, &[Vec::new()], request)?;
        assemble(
            &source.ty,
            request,
            rows.into_iter().next().unwrap_or_default(),
        )
    }

    /// The source's whole value, read once per run.
    fn read_whole(&self, source: &Source) -> Result<Value, ExecutionError> {
        if let Some(value) = self.overrides.get(&address(&source.reader)) {
            return Ok(value.clone());
        }
        if let Some(value) = source.reader.constant() {
            return Ok(value.clone());
        }
        let key = address(&source.reader);
        if let Some((_, value)) = self.reads.borrow().whole.get(&key) {
            return Ok(value.clone());
        }
        let request = Request::default();
        let rows = self.read_rows(&source.reader, &[Vec::new()], &request)?;
        let value = assemble(
            &source.ty,
            &request,
            rows.into_iter().next().unwrap_or_default(),
        )?;
        self.reads
            .borrow_mut()
            .whole
            .insert(key, (source.reader.clone(), value.clone()));
        Ok(value)
    }

    /// The rows of each of `keys`, which are distinct and not empty.
    pub(super) fn read_rows(
        &self,
        reader: &Arc<dyn Reader>,
        keys: &[Key],
        request: &Request,
    ) -> Result<Vec<Vec<Value>>, ExecutionError> {
        let mut rows = vec![Vec::new(); keys.len()];
        // A link with no fields, whose rows are given, is them for each key.
        if keys.iter().all(Vec::is_empty) {
            match self.overrides.get(&address(reader)) {
                Some(Value::List(given)) => return Ok(vec![given.clone(); keys.len()]),
                Some(given) => return Ok(vec![vec![given.clone()]; keys.len()]),
                None => {}
            }
        }
        let failed = |error| self.read_failed(error);
        for batch in reader.read(keys, request, &self.run).map_err(failed)? {
            if self.run.is_cancelled() {
                return Err(ExecutionError("cancelled".to_string()));
            }
            for (key, row) in batch.map_err(failed)?.into_keyed() {
                let Some(rows) = rows.get_mut(key) else {
                    return Err(ExecutionError(format!(
                        "a reader gave a row for key {key} of {}",
                        keys.len()
                    )));
                };
                rows.push(row);
            }
        }
        Ok(rows)
    }

    /// All the rows of the target of the relational link `link`.
    pub(super) fn target(&self, link: &LinkDef) -> Result<Value, ExecutionError> {
        let record = struct_element(&link.ty);
        let list = NqlType::list(
            crate::types::cardinality::Alignment::catalog("target"),
            NqlType::new(record.clone(), false),
            false,
        );
        let target = Source {
            ty: list,
            reader: link.reader.clone(),
        };
        let value = self.read_whole(&target)?;
        if !matches!(value, Value::List(_)) {
            return Err(ExecutionError(format!(
                "the target of link '{}' is not a list",
                link.name
            )));
        }
        Ok(value)
    }

    /// The link's value for each struct of `producer`, read in one call with
    /// each distinct key once. A struct that is null gives null; one that is
    /// an error value, or has one in its key, that error; a null in the key
    /// gives null to a to-one link and no rows to a list.
    pub(crate) fn link(
        &self,
        producer_type: &NqlType,
        producer: &Value,
        link: &LinkDef,
        request: &Request,
    ) -> Result<Value, ExecutionError> {
        let record = struct_element(producer_type);
        let places: Vec<usize> = link
            .on
            .iter()
            .map(|on| record.field_index(on).expect("a key field is stored"))
            .collect();
        let to_many = matches!(link.ty.kind, Kind::List(_));
        let depth = list_depth(producer_type);

        // Each struct's key, replaced by its number among the distinct keys.
        let mut keys: Vec<Key> = Vec::new();
        let mut numbers: HashMap<Vec<ValueKey>, usize> = HashMap::new();
        let numbered = apply_per_row(depth, &[producer], true, &mut |row| {
            let Value::Struct(fields) = row[0] else {
                panic!("a link of {:?}", row[0]);
            };
            let key: Key = places.iter().map(|&place| fields[place].clone()).collect();
            if let Some(error) = key.iter().find(|v| matches!(v, Value::Error(_))) {
                return error.clone();
            }
            // A null key has no rows; aggregates of them are filled in below.
            if key.contains(&Value::Null) {
                return match (to_many, &request.aggregate) {
                    (true, Some(_)) => Value::Bool(false),
                    (true, None) => Value::List(Vec::new()),
                    (false, _) => Value::Null,
                };
            }
            let frozen_key = key.iter().map(ValueKey::exact).collect();
            let number = *numbers.entry(frozen_key).or_insert_with(|| {
                keys.push(key);
                keys.len() - 1
            });
            Value::Int(number as i64)
        });
        // The rows of each key, and from them each key's value. No keys, no read.
        let rows = match keys.is_empty() {
            true => Vec::new(),
            false => self.link_rows(&key_types(record, &places), link, request, &keys)?,
        };
        let of_no_rows = request
            .aggregate
            .as_deref()
            .map(|a| aggregated(a, Vec::new()));
        let values: Vec<Value> = rows
            .into_iter()
            .zip(&keys)
            .map(|(rows, key)| {
                if let Some(aggregations) = &request.aggregate {
                    return aggregated(aggregations, rows);
                }
                if to_many {
                    return Value::List(rows);
                }
                match rows.into_iter().next() {
                    Some(row) => row,
                    // Only the declared type says whether a row may be
                    // missing: an optional key does not excuse a dangling one.
                    None if link.ty.optional => Value::Null,
                    None => {
                        let message: Arc<str> = Arc::from(missing(link, key));
                        self.reads.borrow_mut().missing.push(message.clone());
                        Value::Error(message)
                    }
                }
            })
            .collect();
        Ok(apply_per_row(
            depth,
            &[&numbered],
            false,
            &mut |row| match row[0] {
                Value::Int(number) => values[*number as usize].clone(),
                Value::Bool(false) => of_no_rows.clone().expect("an aggregate"),
                other => other.clone(),
            },
        ))
    }

    /// The rows of each key of `link`, whose fields are of `own`'s types: asked
    /// of its reader, or, for a relational link whose reader does not take keys
    /// or cannot say `target[to = key]` of them, paired here from the reader's
    /// whole rows.
    fn link_rows(
        &self,
        own: &[PrimitiveType],
        link: &LinkDef,
        request: &Request,
        keys: &[Key],
    ) -> Result<Vec<Vec<Value>>, ExecutionError> {
        if link.to.is_empty() {
            return self.read_rows(&link.reader, keys, request);
        }
        let to = target_types(link);
        // A reader that takes the keys also takes what else it accepted, with
        // them, when the plan was made.
        let keys_alone = Request {
            by: link.to.clone(),
            ..Request::default()
        };
        let given = self.overrides.contains_key(&address(&link.reader));
        let keyed = own.iter().zip(&to).all(|(own, to)| keys::keyed(own, to));
        if !given && keyed && link.reader.accept(&keys_alone) == Accept::Exactly {
            let mut by_key = request.clone();
            by_key.by = keys_alone.by;
            return self.read_converted(&link.reader, &to, keys, &by_key);
        }
        // Only the fields used may be left of a request here: rows that have
        // every field satisfy it.
        let unmet = !request.filter.is_empty()
            || !request.order.is_empty()
            || request.limit.is_some()
            || request.aggregate.is_some();
        if unmet {
            return Err(ExecutionError(format!(
                "the reader of link '{}' no longer takes what it accepted",
                link.name
            )));
        }
        let floats: Vec<bool> = own
            .iter()
            .zip(&to)
            .map(|(own, to)| keys::as_floats(own, to))
            .collect();
        let index = self.index(link, &floats)?;
        Ok(keys
            .iter()
            .map(|key| {
                let form = key.iter().zip(&floats);
                let form = form.map(|(value, &float)| keys::matched(value, float));
                let found = form.collect::<Option<Vec<_>>>();
                found
                    .and_then(|form| index.get(&form).cloned())
                    .unwrap_or_default()
            })
            .collect())
    }

    /// The rows of each of `keys` from a reader whose fields are of `types`:
    /// each key converted to them, and no rows for one with no equal there.
    pub(super) fn read_converted(
        &self,
        reader: &Arc<dyn Reader>,
        types: &[PrimitiveType],
        keys: &[Key],
        request: &Request,
    ) -> Result<Vec<Vec<Value>>, ExecutionError> {
        let mut sent: Vec<Key> = Vec::new();
        let mut numbers: HashMap<Vec<ValueKey>, usize> = HashMap::new();
        let places: Vec<Option<usize>> = keys
            .iter()
            .map(|key| {
                let values = key.iter().zip(types);
                let values = values.map(|(value, ty)| keys::converted(value, ty));
                let key: Key = values.collect::<Option<_>>()?;
                let form = key.iter().map(ValueKey::exact).collect();
                Some(*numbers.entry(form).or_insert_with(|| {
                    sent.push(key);
                    sent.len() - 1
                }))
            })
            .collect();
        let rows = match sent.is_empty() {
            true => Vec::new(),
            false => self.read_rows(reader, &sent, request)?,
        };
        Ok(places
            .into_iter()
            .map(|place| place.map_or_else(Vec::new, |place| rows[place].clone()))
            .collect())
    }

    /// The target's rows by their `to` fields, built once per run.
    fn index(&self, link: &LinkDef, floats: &[bool]) -> Result<Arc<Index>, ExecutionError> {
        let key = (address(&link.reader), link.to.clone(), floats.to_vec());
        if let Some(index) = self.reads.borrow().indexes.get(&key) {
            return Ok(index.clone());
        }
        let record = struct_element(&link.ty);
        let places: Vec<usize> = link
            .to
            .iter()
            .map(|to| record.field_index(to).expect("a target field is stored"))
            .collect();
        let Value::List(rows) = self.target(link)? else {
            unreachable!("a target is a list");
        };
        let mut index = Index::new();
        for row in rows {
            let Value::Struct(fields) = &row else {
                continue;
            };
            // A row with no value in a `to` field matches no key.
            let form = places.iter().zip(floats);
            let form = form.map(|(&place, &float)| keys::matched(&fields[place], float));
            if let Some(form) = form.collect::<Option<Vec<_>>>() {
                index.entry(form).or_default().push(row);
            }
        }
        let index = Arc::new(index);
        self.reads.borrow_mut().indexes.insert(key, index.clone());
        Ok(index)
    }
}

/// The types of the fields at `places` of `record`.
fn key_types(record: &StructType, places: &[usize]) -> Vec<PrimitiveType> {
    let of = |&place: &usize| record.fields[place].ty.kind.as_primitive().cloned();
    places.iter().filter_map(of).collect()
}

/// The types of a relational link's `to` fields.
fn target_types(link: &LinkDef) -> Vec<PrimitiveType> {
    let record = struct_element(&link.ty);
    let of = |to: &String| record.get_field(to).ty.kind.as_primitive().cloned();
    link.to.iter().filter_map(of).collect()
}

/// `no 'customer' for customer_id = 7`.
pub(crate) fn missing(link: &LinkDef, key: &[Value]) -> String {
    let fields: Vec<String> = link
        .on
        .iter()
        .zip(key)
        .map(|(on, value)| format!("{on} = {}", format_literal(value)))
        .collect();
    format!("no '{}' for {}", link.name, fields.join(", "))
}

/// A source's value from the rows its reader gave.
pub(super) fn assemble(
    ty: &NqlType,
    request: &Request,
    rows: Vec<Value>,
) -> Result<Value, ExecutionError> {
    if let Some(aggregations) = &request.aggregate {
        return Ok(aggregated(aggregations, rows));
    }
    if list_depth(ty) > 0 {
        return Ok(Value::List(rows));
    }
    match rows.into_iter().next() {
        Some(row) => Ok(row),
        None if ty.optional => Ok(Value::Null),
        None => Err(ExecutionError("a source gave no value".to_string())),
    }
}

/// The value of the one aggregate the plan pushes down per read, from its row
/// for one key, or of no rows where the reader left the key out.
fn aggregated(aggregations: &[Aggregation], rows: Vec<Value>) -> Value {
    let [aggregation] = aggregations else {
        panic!("a read with {} aggregates", aggregations.len());
    };
    match rows.into_iter().next() {
        Some(Value::Struct(values)) => values.into_iter().next().unwrap_or(Value::Null),
        Some(other) => other,
        None => aggregation.empty.clone(),
    }
}
