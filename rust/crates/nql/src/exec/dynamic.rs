//! Evaluates the nodes on `dynamic` values and `struct(…)`.

use std::sync::Arc;

use super::{apply_per_row, first_error};
use crate::plan::dynamic::{is_dynamic, DynamicNode};
use crate::plan::node::{NodeId, Plan};
use crate::types::domain::{convert, shown, text_form, Domain};
use crate::types::element::Kind;
use crate::types::syntax::cast_target_syntax;
use crate::types::ty::{list_depth, strip, NqlType};
use crate::types::value::{Object, TypeKind, TypeValue, Value};

pub(super) fn eval(
    plan: &Plan,
    node: &DynamicNode,
    output_type: &NqlType,
    values: &[Option<Value>],
) -> Value {
    let child = |node: NodeId| -> &Value {
        values[node.index()]
            .as_ref()
            .expect("a child is evaluated before its parent")
    };
    let depth_of = |node: NodeId| list_depth(plan.ty(node));
    match node {
        DynamicNode::Field {
            producer,
            field_name,
        } => apply_per_row(
            depth_of(*producer),
            &[child(*producer)],
            false,
            &mut |row| read(row[0], field_name),
        ),
        DynamicNode::Elements { input } => apply_per_row(
            depth_of(*input),
            &[child(*input)],
            false,
            &mut |row| match row[0] {
                Value::Error(_) | Value::List(_) => row[0].clone(),
                Value::Null => Value::List(Vec::new()),
                value => Value::List(vec![value.clone()]),
            },
        ),
        DynamicNode::Collect { input, value } => {
            let depth = depth_of(*input);
            let item_type = strip(plan.ty(*value), depth + 1);
            apply_per_row(depth, &[child(*input), child(*value)], false, &mut |row| {
                collect(row[0], row[1], item_type)
            })
        }
        DynamicNode::Cast {
            operand,
            cast_if,
            depth,
        } => {
            let source = strip(plan.ty(*operand), *depth);
            let target = strip(output_type, *depth);
            apply_per_row(*depth, &[child(*operand)], false, &mut |row| {
                // An error value the value holds stays, under `::?` too.
                if let Some(message) = first_error(row[0]) {
                    return Value::Error(message.clone());
                }
                match cast(row[0], source, target, &mut Vec::new()) {
                    Ok(value) => value,
                    Err(_) if *cast_if => Value::Null,
                    Err(message) => Value::Error(Arc::from(message)),
                }
            })
        }
        DynamicNode::Entries { operand } => apply_per_row(
            depth_of(*operand),
            &[child(*operand)],
            false,
            &mut |row| match row[0] {
                Value::Error(_) => row[0].clone(),
                Value::Object(object) => Value::List(
                    object
                        .iter()
                        .map(|(key, value)| {
                            Value::Struct(vec![Value::Text(key.into()), value.clone()])
                        })
                        .collect(),
                ),
                _ => Value::Null,
            },
        ),
        DynamicNode::KindOf { operand } => apply_per_row(
            depth_of(*operand),
            &[child(*operand)],
            false,
            &mut |row| match row[0] {
                Value::Error(_) => row[0].clone(),
                Value::Null => Value::Null,
                value => Value::Text(kind_of(value).into()),
            },
        ),
    }
}

/// `struct(…)` of the types `fields`, in order.
pub(super) fn struct_type(names: &[String], fields: &[&Value]) -> Value {
    let fields = names
        .iter()
        .zip(fields)
        .map(|(name, value)| match value {
            Value::Type(t) => (Arc::from(name.as_str()), (**t).clone()),
            other => panic!("{other:?} is not a type"),
        })
        .collect();
    Value::Type(Arc::new(TypeValue {
        kind: TypeKind::Struct(fields),
        optional: false,
    }))
}

/// The field of an object, through arrays; null for anything else.
fn read(value: &Value, name: &str) -> Value {
    match value {
        Value::Object(object) => object.get(name).cloned().unwrap_or(Value::Null),
        Value::List(items) => Value::List(items.iter().map(|item| read(item, name)).collect()),
        Value::Error(_) => value.clone(),
        _ => Value::Null,
    }
}

fn kind_of(value: &Value) -> &'static str {
    match value {
        Value::Object(_) => "object",
        Value::List(_) => "list",
        Value::Text(_) => "text",
        Value::Int(_) => "int",
        // A number is an int where `::int` takes it, as `1.0` is `1`.
        Value::Float(x) if x.fract() == 0.0 && x.abs() < 9.2e18 => "int",
        Value::Float(_) => "float",
        Value::Bool(_) => "bool",
        Value::Decimal(d) if d.to_i128().is_some_and(|n| i64::try_from(n).is_ok()) => "int",
        Value::Decimal(_) => "decimal",
        Value::Bytes(_) => "bytes",
        Value::Date(_) => "date",
        Value::Timestamp(_) => "timestamp",
        Value::Type(_) => "type",
        Value::Null | Value::Struct(_) | Value::Error(_) => {
            panic!("{value:?} is not a dynamic value")
        }
    }
}

/// The result of a step on `input`, one dynamic value, from `results`, one per
/// element of it.
fn collect(input: &Value, results: &Value, item_type: &NqlType) -> Value {
    if let Value::Error(_) = input {
        return input.clone();
    }
    if let Value::Error(_) = results {
        return results.clone();
    }
    if let Value::Null = input {
        return Value::Null;
    }
    let Value::List(results) = results else {
        panic!("a step's results are {results:?}");
    };
    match input {
        Value::List(_) => Value::List(
            results
                .iter()
                .map(|result| to_dynamic(result, item_type))
                .collect(),
        ),
        _ => results
            .first()
            .map_or(Value::Null, |result| to_dynamic(result, item_type)),
    }
}

/// `value`, of type `ty`, as a dynamic value: a struct is an object.
fn to_dynamic(value: &Value, ty: &NqlType) -> Value {
    match (value, &ty.kind) {
        (Value::Struct(values), Kind::Struct(struct_type)) => {
            Value::Object(Arc::new(Object::from_pairs(
                struct_type
                    .fields
                    .iter()
                    .zip(values)
                    .map(|(field, v)| (field.name.as_str(), to_dynamic(v, &field.ty))),
            )))
        }
        (Value::List(items), Kind::List(list)) => Value::List(
            items
                .iter()
                .map(|item| to_dynamic(item, &list.item))
                .collect(),
        ),
        (value, Kind::Primitive(primitive)) => describing(value, primitive.domain()),
        _ => value.clone(),
    }
}

/// A present scalar of `domain` as a value that says what it is by itself,
/// as a dynamic value must: a float of 32 bits as the shortest digits that
/// give it, a zoned timestamp as its text, which says the zone, and an
/// integer as one where `Int` holds it.
fn describing(value: &Value, domain: &Domain) -> Value {
    match (value, domain) {
        (Value::Float(_), Domain::Float { bits: 32 }) => {
            let shortest = text_form(value, domain);
            Value::Float(shortest.parse().unwrap_or(f64::NAN))
        }
        (Value::Timestamp(_), Domain::Timestamp { zoned: true, .. }) => {
            Value::Text(text_form(value, domain).into())
        }
        (Value::Decimal(d), Domain::Integer { .. }) => d
            .to_i128()
            .and_then(|n| i64::try_from(n).ok())
            .map_or_else(|| value.clone(), Value::Int),
        _ => value.clone(),
    }
}

/// Where in a value a cast is: `[2].user.age`.
enum Step {
    Index(usize),
    Field(Arc<str>),
}

fn at(path: &[Step]) -> String {
    let mut written = String::new();
    for step in path {
        match step {
            Step::Index(index) => written.push_str(&format!("[{index}]")),
            Step::Field(name) => {
                if !written.is_empty() {
                    written.push('.');
                }
                written.push_str(name);
            }
        }
    }
    if written.is_empty() {
        written
    } else {
        format!(" at {written}")
    }
}

/// `value`, of `source`, as a value of `target`; the message says what was
/// found where.
fn cast(
    value: &Value,
    source: &NqlType,
    target: &NqlType,
    path: &mut Vec<Step>,
) -> Result<Value, String> {
    let failed = |path: &[Step]| {
        let mut wanted = target.clone();
        wanted.optional = false;
        let found = shown(value, &Domain::Dynamic);
        format!(
            "cannot cast {found} to {}{}",
            cast_target_syntax(&wanted),
            at(path)
        )
    };
    if let Value::Null = value {
        if target.optional {
            return Ok(Value::Null);
        }
        return Err(failed(path));
    }
    let from_dynamic = matches!(source.kind, Kind::Primitive(_)) && is_dynamic(source);
    match &target.kind {
        _ if is_dynamic(target) && !matches!(target.kind, Kind::List(_)) => {
            Ok(to_dynamic(value, source))
        }
        Kind::Primitive(primitive) => convert(
            value,
            &Domain::Dynamic,
            primitive.domain(),
            primitive.qualified_name(),
        )
        .map_err(|message| format!("{message}{}", at(path))),
        Kind::List(list) => {
            let Value::List(items) = value else {
                return Err(failed(path));
            };
            let item_source = match &source.kind {
                Kind::List(source) => &source.item,
                _ => source,
            };
            let mut converted = Vec::with_capacity(items.len());
            for (index, item) in items.iter().enumerate() {
                path.push(Step::Index(index));
                converted.push(cast(item, item_source, &list.item, path)?);
                path.pop();
            }
            Ok(Value::List(converted))
        }
        Kind::Struct(struct_type) => {
            let Value::Object(object) = value else {
                return Err(failed(path));
            };
            assert!(from_dynamic, "a struct from a typed value");
            let mut fields = Vec::with_capacity(struct_type.fields.len());
            for field in &struct_type.fields {
                path.push(Step::Field(field.name.as_str().into()));
                let found = object.get(&field.name).unwrap_or(&Value::Null);
                fields.push(cast(found, source, &field.ty, path)?);
                path.pop();
            }
            Ok(Value::Struct(fields))
        }
    }
}
