//! Whether a value has a type: the port of `conforms` in
//! `python/tests/type_checked_executor.py`, kept here so C5's checked
//! executor can use it too.

use crate::types::domain::holds;
use crate::types::element::Kind;
use crate::types::ty::NqlType;
use crate::types::value::Value;

/// Why `value` does not have type `ty`, or None if it does. Null may appear
/// only where the type is optional; an error value may appear anywhere. A
/// struct is a `Value::Struct` with one value per field of the type.
pub fn conforms(value: &Value, ty: &NqlType) -> Option<String> {
    check(value, ty, 0)
}

/// Whether a value of primitive `name` is `value`, by the Python class of the
/// primitive's values.
fn is_value_of(name: &str, value: &Value) -> bool {
    match name {
        "int" => matches!(value, Value::Int(_)),
        "float" => matches!(value, Value::Float(_)),
        "bool" => matches!(value, Value::Bool(_)),
        "text" => matches!(value, Value::Text(_)),
        "dynamic" => !matches!(value, Value::Struct(_)),
        "type" => matches!(value, Value::Type(_)),
        other => panic!("no value class for primitive {other:?}"),
    }
}

fn check(value: &Value, ty: &NqlType, level: usize) -> Option<String> {
    if let Value::Error(_) = value {
        return None;
    }
    if let Value::Null = value {
        if ty.optional {
            return None;
        }
        return Some(format!("null at level {level} of a non-optional"));
    }
    match &ty.kind {
        Kind::List(list) => {
            let Value::List(items) = value else {
                return Some(format!("expected a list at level {level}, got {value:?}"));
            };
            items
                .iter()
                .find_map(|item| check(item, &list.item, level + 1))
        }
        Kind::Struct(struct_type) => {
            let names: Vec<&str> = struct_type.fields.iter().map(|f| f.name.as_str()).collect();
            let Value::Struct(values) = value else {
                return Some(format!("expected struct with {names:?}, got {value:?}"));
            };
            if values.len() != struct_type.fields.len() {
                return Some(format!("expected struct with {names:?}, got {value:?}"));
            }
            struct_type
                .fields
                .iter()
                .zip(values)
                .find_map(|(field, field_value)| {
                    check(field_value, &field.ty, 0)
                        .map(|problem| format!("{}: {problem}", field.name))
                })
        }
        Kind::Primitive(primitive) => {
            // The reference's own types have one representation; any other has
            // the values its domain holds.
            let conforms = match primitive.qualified_name() {
                name @ ("int" | "float" | "bool" | "text" | "type" | "dynamic") => {
                    is_value_of(name, value)
                }
                _ => holds(primitive.domain(), value),
            };
            if conforms {
                None
            } else {
                Some(format!("{value:?} is not a {}", primitive.name()))
            }
        }
    }
}
