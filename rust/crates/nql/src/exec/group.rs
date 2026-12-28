//! `group`: partitioning the rows of a list by their keys.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::hash::{Hash, Hasher};
use std::mem;

use crate::types::nql_type::NqlType;
use crate::types::value::{Scalar, TypeValue, TypeValueKind, Value};

use super::{apply_per_present_row, list_of};

/// The positions of the input struct's fields that a `GroupBy` node keeps in
/// its `value` rows: those its output's `value` type lists.
pub(super) fn kept_fields(input_type: &NqlType, output_type: &NqlType) -> Vec<usize> {
    let value_field = output_type.struct_element().field("value");
    let value_type = &value_field.expect("a group has a value").field_type;
    let value_struct = value_type.struct_element();
    let input_fields = input_type.struct_element().fields.iter().enumerate();
    input_fields
        .filter(|(_, field)| value_struct.field(&field.name).is_some())
        .map(|(index, _)| index)
        .collect()
}

/// Groups the rows of `value` by `key`, the key struct of each row (same
/// nesting as `value`), once per row of the first `context_depth` axes, in the
/// list of rows on the next axis.
pub(super) fn group_by(value: &Value, key: &Value, kept: &[usize], context_depth: usize) -> Value {
    apply_per_present_row(context_depth, &[value, key], &mut |row| {
        group_rows(list_of(row[0]), list_of(row[1]), kept)
    })
}

/// The groups of `rows`, each `{key, value}`, in order of first occurrence;
/// the key shown is the first one seen. A key that holds an error value makes
/// the groups that error, since the groups are unknown; a row that is an error
/// value joins its key's group as it is.
fn group_rows(rows: &[Value], row_keys: &[Value], kept: &[usize]) -> Value {
    if let Some(error) = row_keys.iter().find_map(Value::first_error) {
        return Value::Error(error.clone());
    }
    assert_eq!(
        rows.len(),
        row_keys.len(),
        "group lists of different lengths"
    );

    // Each row joins the group of its key.
    let mut index_of: HashMap<GroupKey<'_>, usize> = HashMap::new();
    let mut groups: Vec<(&Value, Vec<Value>)> = Vec::new();
    for (row, row_key) in rows.iter().zip(row_keys) {
        assert!(
            matches!(row_key, Value::Struct(_)),
            "a row key is {row_key:?}"
        );
        let value_row = match row {
            Value::Error(_) => row.clone(),
            // Nothing dropped: the row is shared.
            Value::Struct(fields) if fields.len() == kept.len() => row.clone(),
            Value::Struct(fields) => {
                Value::Struct(kept.iter().map(|&index| fields[index].clone()).collect())
            }
            other => panic!("a group row is {other:?}"),
        };
        let index = match index_of.entry(GroupKey(row_key)) {
            Entry::Occupied(entry) => *entry.get(),
            Entry::Vacant(entry) => {
                groups.push((row_key, Vec::new()));
                *entry.insert(groups.len() - 1)
            }
        };
        groups[index].1.push(value_row);
    }

    let groups = groups
        .into_iter()
        .map(|(key, members)| Value::Struct([key.clone(), Value::List(members.into())].into()));
    Value::List(groups.collect())
}

/// A key value as `group` compares it: structs field by field, lists element by
/// element in order; `0.0` and `-0.0` are equal, and every NaN equals every
/// NaN.
struct GroupKey<'v>(&'v Value);

impl PartialEq for GroupKey<'_> {
    fn eq(&self, other: &Self) -> bool {
        same_key(self.0, other.0)
    }
}

impl Eq for GroupKey<'_> {}

impl Hash for GroupKey<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        hash_key(self.0, state);
    }
}

fn same_key(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Scalar(Scalar::Float(a)), Value::Scalar(Scalar::Float(b))) => {
            float_bits(*a) == float_bits(*b)
        }
        (Value::Struct(a), Value::Struct(b)) | (Value::List(a), Value::List(b)) => {
            a.len() == b.len() && a.iter().zip(b.iter()).all(|(a, b)| same_key(a, b))
        }
        // Null, and the other scalars; values of different kinds differ.
        _ => a == b,
    }
}

/// Feeds `state` what [`same_key`] compares.
fn hash_key<H: Hasher>(value: &Value, state: &mut H) {
    mem::discriminant(value).hash(state);
    match value {
        Value::Null => {}
        Value::Scalar(scalar) => hash_scalar(scalar, state),
        Value::Struct(items) | Value::List(items) => {
            items.len().hash(state);
            for item in items.iter() {
                hash_key(item, state);
            }
        }
        Value::Error(error) => panic!("an error value in a group key: {error:?}"),
    }
}

fn hash_scalar<H: Hasher>(scalar: &Scalar, state: &mut H) {
    mem::discriminant(scalar).hash(state);
    match scalar {
        Scalar::Bool(value) => value.hash(state),
        Scalar::Int(value) => value.hash(state),
        Scalar::Float(value) => float_bits(*value).hash(state),
        Scalar::Text(value) => value.hash(state),
        Scalar::Type(value) => hash_type(value, state),
    }
}

/// The bits of `x`, one pattern for both zeros and one for every NaN.
fn float_bits(x: f64) -> u64 {
    if x.is_nan() {
        f64::NAN.to_bits()
    } else if x == 0.0 {
        0.0f64.to_bits()
    } else {
        x.to_bits()
    }
}

/// [`TypeValue`] has no `Hash`, so its structure is hashed here.
fn hash_type<H: Hasher>(type_value: &TypeValue, state: &mut H) {
    type_value.optional.hash(state);
    mem::discriminant(&type_value.kind).hash(state);
    match &type_value.kind {
        TypeValueKind::Primitive(primitive) => primitive.hash(state),
        TypeValueKind::List(item) => hash_type(item, state),
    }
}
