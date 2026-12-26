//! One type that fits all the rows read.

use std::collections::HashMap;
use std::sync::Arc;

use nql::package::{field, list, optional, primitive};
use nql::types::element::PrimitiveType;
use nql::types::ty::NqlType;
use nql::types::value::Value;

/// An object with more keys than this over the rows is a map, not a struct.
const MAX_FIELDS: usize = 64;

/// What the values seen at one place are.
#[derive(Default)]
pub(crate) struct Shape {
    kind: Seen,
    null: bool,
}

#[derive(Default)]
enum Seen {
    /// Nothing but null.
    #[default]
    Nothing,
    Bool,
    Int,
    Decimal,
    Float,
    Text,
    List(Box<Shape>),
    Struct(Fields),
    /// Kinds that disagree, or a map.
    Dynamic,
}

#[derive(Default)]
struct Fields {
    /// In the order first seen, with how many objects had each.
    fields: Vec<(Arc<str>, Shape, u64)>,
    places: HashMap<Arc<str>, usize>,
    objects: u64,
}

impl Fields {
    /// False where the keys are too many for a struct.
    fn add<'a>(&mut self, object: impl Iterator<Item = (&'a str, &'a Value)>) -> bool {
        self.objects += 1;
        for (key, value) in object {
            let place = match self.places.get(key) {
                Some(&place) => place,
                None if self.fields.len() == MAX_FIELDS => return false,
                None => {
                    let key: Arc<str> = Arc::from(key);
                    self.places.insert(key.clone(), self.fields.len());
                    self.fields.push((key, Shape::default(), 0));
                    self.fields.len() - 1
                }
            };
            self.fields[place].1.add(value);
            self.fields[place].2 += 1;
        }
        true
    }
}

impl Shape {
    pub fn add(&mut self, value: &Value) {
        let kind = std::mem::take(&mut self.kind);
        self.kind = match (kind, value) {
            (kind, Value::Null) => {
                self.null = true;
                kind
            }
            (Seen::Nothing | Seen::Bool, Value::Bool(_)) => Seen::Bool,
            (Seen::Nothing | Seen::Int, Value::Int(_)) => Seen::Int,
            (Seen::Nothing | Seen::Text, Value::Text(_)) => Seen::Text,
            (Seen::Nothing | Seen::Int | Seen::Decimal, Value::Decimal(_)) => Seen::Decimal,
            (Seen::Decimal, Value::Int(_)) => Seen::Decimal,
            (Seen::Nothing | Seen::Int | Seen::Decimal | Seen::Float, Value::Float(_)) => {
                Seen::Float
            }
            (Seen::Float, Value::Int(_) | Value::Decimal(_)) => Seen::Float,
            (Seen::Nothing, Value::List(items)) => add_items(Box::default(), items),
            (Seen::List(element), Value::List(items)) => add_items(element, items),
            (Seen::Nothing, Value::Object(object)) => add_fields(Fields::default(), object.iter()),
            (Seen::Struct(fields), Value::Object(object)) => add_fields(fields, object.iter()),
            _ => Seen::Dynamic,
        };
    }

    pub fn ty(&self) -> NqlType {
        let dynamic = || primitive(&PrimitiveType::new("dynamic"));
        let ty = match &self.kind {
            Seen::Nothing if self.null => optional(dynamic()),
            Seen::Nothing | Seen::Dynamic => dynamic(),
            Seen::Bool => primitive(&PrimitiveType::bool()),
            Seen::Int => primitive(&PrimitiveType::new("int")),
            Seen::Decimal => primitive(&PrimitiveType::new("decimal")),
            Seen::Float => primitive(&PrimitiveType::new("float")),
            Seen::Text => primitive(&PrimitiveType::new("text")),
            Seen::List(element) => list(element.ty()),
            // A struct needs a field.
            Seen::Struct(fields) if fields.fields.is_empty() => dynamic(),
            Seen::Struct(fields) => NqlType::structure(
                fields
                    .fields
                    .iter()
                    .map(|(name, shape, seen)| {
                        let ty = shape.ty();
                        let missed = *seen < fields.objects;
                        field(name, if missed { optional(ty) } else { ty })
                    })
                    .collect(),
                false,
            ),
        };
        if self.null {
            optional(ty)
        } else {
            ty
        }
    }
}

fn add_items(mut element: Box<Shape>, items: &[Value]) -> Seen {
    for item in items {
        element.add(item);
    }
    Seen::List(element)
}

fn add_fields<'a>(mut fields: Fields, object: impl Iterator<Item = (&'a str, &'a Value)>) -> Seen {
    if fields.add(object) {
        Seen::Struct(fields)
    } else {
        Seen::Dynamic
    }
}
