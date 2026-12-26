//! `Held`: a value whose lists know their elements' ids.

use std::collections::HashMap;
use std::sync::Arc;

use super::rows::Rows;
use crate::types::element::Kind;
use crate::types::ty::NqlType;
use crate::types::value::{Object, Value};

/// A value with ids. A clone of a struct or a list is O(1); a `Value` is
/// cloned as `Value` is, so that a dynamic array, which stays a `Value::List`,
/// is copied.
///
/// Equality is exact, so that equal values are written the same: a float by
/// its bits (every NaN equal), a decimal by its digits and scale. The keys of a
/// dynamic object are in any order, and lists' forms do not matter.
#[derive(Clone, Debug)]
pub enum Held {
    /// A primitive, a null, an error, a type or a dynamic value.
    Value(Value),
    Struct(Arc<[Held]>),
    List(Rows),
}

impl Held {
    /// `value`, of type `ty`. A list's ids are its indexes.
    pub fn new(value: Value, ty: &NqlType) -> Held {
        match (&ty.kind, value) {
            (Kind::Struct(structure), Value::Struct(fields)) => Held::Struct(
                fields
                    .into_iter()
                    .zip(&structure.fields)
                    .map(|(value, field)| Held::new(value, &field.ty))
                    .collect(),
            ),
            (Kind::List(list), Value::List(items)) => Held::List(Rows::from_items(
                items
                    .into_iter()
                    .map(|item| Held::new(item, &list.item))
                    .collect(),
            )),
            (_, value) => Held::Value(value),
        }
    }

    /// The plain value, lists in place order.
    pub fn to_value(&self) -> Value {
        match self {
            Held::Value(value) => value.clone(),
            Held::Struct(fields) => Value::Struct(fields.iter().map(Held::to_value).collect()),
            Held::List(rows) => Value::List(rows.values().map(Held::to_value).collect()),
        }
    }

    /// A field of a struct; of a null or an error struct, the null or the
    /// error itself. Panics on any other value.
    pub fn field(&self, index: usize) -> &Held {
        match self {
            Held::Struct(fields) => &fields[index],
            Held::Value(Value::Null | Value::Error(_)) => self,
            other => panic!("{other:?} has no fields"),
        }
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Held::Value(Value::Null))
    }

    pub fn is_error(&self) -> bool {
        matches!(self, Held::Value(Value::Error(_)))
    }

    /// How many primitives it holds, at least one.
    pub(super) fn leaves(&self) -> usize {
        let leaves = match self {
            Held::Value(_) => 1,
            Held::Struct(fields) => fields.iter().map(Held::leaves).sum(),
            Held::List(rows) => rows.values().map(Held::leaves).sum(),
        };
        leaves.max(1)
    }
}

impl PartialEq for Held {
    fn eq(&self, other: &Held) -> bool {
        match (self, other) {
            (Held::Value(a), Held::Value(b)) => identical(a, b),
            (Held::Struct(a), Held::Struct(b)) => Arc::ptr_eq(a, b) || a == b,
            (Held::List(a), Held::List(b)) => a == b,
            _ => false,
        }
    }
}

/// Whether two values are written the same, but for the order of objects' keys.
pub(super) fn identical(a: &Value, b: &Value) -> bool {
    let all = |a: &[Value], b: &[Value]| {
        a.len() == b.len() && a.iter().zip(b).all(|(a, b)| identical(a, b))
    };
    match (a, b) {
        (Value::Float(a), Value::Float(b)) if a.is_nan() => b.is_nan(),
        (Value::Float(a), Value::Float(b)) => a.to_bits() == b.to_bits(),
        (Value::Decimal(a), Value::Decimal(b)) => {
            (a.coefficient(), a.scale()) == (b.coefficient(), b.scale())
        }
        (Value::Struct(a), Value::Struct(b)) => all(a, b),
        (Value::List(a), Value::List(b)) => all(a, b),
        (Value::Object(a), Value::Object(b)) => Arc::ptr_eq(a, b) || identical_objects(a, b),
        _ => a == b,
    }
}

fn identical_objects(a: &Object, b: &Object) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let others = by_key(b);
    a.iter()
        .all(|(key, value)| others.get(key).is_some_and(|other| identical(value, other)))
}

/// An object's values by key: `Object::get` looks through them all.
pub(super) fn by_key(object: &Object) -> HashMap<&str, &Value> {
    object.iter().collect()
}
