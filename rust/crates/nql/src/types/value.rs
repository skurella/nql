//! Values: what a query computes, and checking a value against a type. A
//! value does not hold its type; it is read by it.

use std::fmt;
use std::sync::Arc;

use crate::types::nql_type::{CatalogPrimitive, Kind, NqlType, PrimitiveType};

/// A value of a primitive type that is present. `==` is exact: floats are
/// equal when their bits are, so NaN equals itself and `-0.0` differs from
/// `0.0`. It is not the language's `=`, nor how `group` compares keys.
#[derive(Clone, Debug)]
pub enum Scalar {
    /// A `bool`.
    Bool(bool),
    /// A 64-bit int.
    Int(i64),
    /// A 64-bit float.
    Float(f64),
    /// A text.
    Text(Arc<str>),
    /// A type as a value.
    Type(TypeValue),
}

impl Scalar {
    /// The machine representation that holds the value.
    pub fn representation(&self) -> Representation {
        match self {
            Scalar::Bool(_) => Representation::Bool,
            Scalar::Int(_) => Representation::Int,
            Scalar::Float(_) => Representation::Float,
            Scalar::Text(_) => Representation::Text,
            Scalar::Type(_) => Representation::Type,
        }
    }
}

impl PartialEq for Scalar {
    fn eq(&self, other: &Scalar) -> bool {
        match (self, other) {
            (Scalar::Bool(a), Scalar::Bool(b)) => a == b,
            (Scalar::Int(a), Scalar::Int(b)) => a == b,
            (Scalar::Float(a), Scalar::Float(b)) => a.to_bits() == b.to_bits(),
            (Scalar::Text(a), Scalar::Text(b)) => a == b,
            (Scalar::Type(a), Scalar::Type(b)) => a == b,
            // The variants differ. Each variant needs an arm above.
            _ => false,
        }
    }
}

impl Eq for Scalar {}

/// A value of any type. Lists and structs are shared, so a clone copies a
/// pointer. `==` is exact, as for [`Scalar`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    /// Null, the value an optional type adds.
    Null,
    /// A value of a primitive type.
    Scalar(Scalar),
    /// A struct: its fields' values, in the order of its type, which has
    /// their names.
    Struct(Arc<[Value]>),
    /// A list: its elements.
    List(Arc<[Value]>),
    /// What stands where a computation failed.
    Error(ErrorValue),
}

impl Value {
    /// The first error value in this one, walking struct fields and list
    /// elements in order, or `None` if it holds none.
    pub fn first_error(&self) -> Option<&ErrorValue> {
        match self {
            Value::Error(error) => Some(error),
            Value::Struct(values) | Value::List(values) => {
                values.iter().find_map(Value::first_error)
            }
            Value::Null | Value::Scalar(_) => None,
        }
    }
}

impl From<Scalar> for Value {
    fn from(scalar: Scalar) -> Value {
        Value::Scalar(scalar)
    }
}

/// A type as a value, the value of the name `int`, of `int?` or of
/// `list(int)`: its kind and whether a value of it may be null, as in
/// [`NqlType`], but without alignments, since a type written in a query
/// belongs to no list. Its text is the type as a query writes it: `int`,
/// `int?`, `list(int?)?`. A clone shares what is nested, a list's type of
/// element.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypeValue {
    /// What the type is.
    pub kind: TypeValueKind,
    /// Whether a value of the type may be null.
    pub optional: bool,
}

/// What a type as a value is, apart from whether it may be null.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TypeValueKind {
    /// A primitive.
    Primitive(PrimitiveType),
    /// A list, of this type of element.
    List(Arc<TypeValue>),
}

impl fmt::Display for TypeValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.kind {
            TypeValueKind::Primitive(primitive) => f.write_str(primitive.name())?,
            TypeValueKind::List(item) => write!(f, "list({item})")?,
        }
        if self.optional {
            f.write_str("?")?;
        }
        Ok(())
    }
}

/// What a kernel gives where its computation fails, e.g. a division by zero.
/// Nodes pass it along like any value; it fails the query only if the query's
/// result holds it, so an error the result does not need is never raised.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ErrorValue {
    /// What failed.
    pub message: Arc<str>,
}

/// How the values of a primitive are held: one per variant of [`Scalar`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Representation {
    Bool,
    Int,
    Float,
    Text,
    Type,
}

/// The first of `values` that is itself an error value, not looking inside
/// structs or lists.
pub fn error_among(values: &[Value]) -> Option<&ErrorValue> {
    values.iter().find_map(|value| match value {
        Value::Error(error) => Some(error),
        _ => None,
    })
}

/// Checks that `value` has type `nql_type`; the error says why it does not.
/// Null may appear only where the type is optional; an error value may appear
/// anywhere. A struct value has no field names, so only the number of its
/// values is checked against the fields. `representation` says how the values
/// of a catalog's primitive are held.
pub fn conforms(
    value: &Value,
    nql_type: &NqlType,
    representation: &dyn Fn(&CatalogPrimitive) -> Representation,
) -> Result<(), String> {
    // The core fixes how its own primitives are held.
    let held_as = |primitive: &PrimitiveType| match primitive {
        PrimitiveType::Bool => Representation::Bool,
        PrimitiveType::Type => Representation::Type,
        PrimitiveType::Catalog(catalog_primitive) => representation(catalog_primitive),
    };

    match (value, &nql_type.kind) {
        // Error values and null.
        (Value::Error(_), _) => Ok(()),
        (Value::Null, _) if nql_type.optional => Ok(()),
        (Value::Null, _) => Err("null where the type is not optional".to_string()),

        // A list holds elements of the item type.
        (Value::List(items), Kind::List(list)) => items
            .iter()
            .try_for_each(|item| conforms(item, &list.item, representation)),

        // A struct holds one value per field.
        (Value::Struct(values), Kind::Struct(struct_type)) => {
            let (found, expected) = (values.len(), struct_type.fields.len());
            if found != expected {
                return Err(format!("{found} values in a struct of {expected} fields"));
            }
            values
                .iter()
                .zip(struct_type.fields.iter())
                .try_for_each(|(value, field)| {
                    conforms(value, &field.field_type, representation)
                        .map_err(|problem| format!("{}: {problem}", field.name))
                })
        }

        // A scalar is held as its primitive says.
        (Value::Scalar(scalar), Kind::Primitive(primitive))
            if scalar.representation() == held_as(primitive) =>
        {
            Ok(())
        }

        // Anything else is of another kind than the type.
        (_, Kind::List(_)) => Err(format!("expected a list, got {value:?}")),
        (_, Kind::Struct(_)) => Err(format!("expected a struct, got {value:?}")),
        (_, Kind::Primitive(primitive)) => Err(format!(
            "{value:?} is not a value of '{}'",
            primitive.name()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::test_support::{axis, int, optional, primitive, struct_of};

    fn type_value(name: &str, optional: bool) -> TypeValue {
        TypeValue {
            kind: TypeValueKind::Primitive(PrimitiveType::from_name(name)),
            optional,
        }
    }

    fn list_of(item: TypeValue, optional: bool) -> TypeValue {
        TypeValue {
            kind: TypeValueKind::List(Arc::new(item)),
            optional,
        }
    }

    fn int_value(n: i64) -> Value {
        Scalar::Int(n).into()
    }

    fn list_value(values: &[Value]) -> Value {
        Value::List(values.into())
    }

    fn struct_value(values: &[Value]) -> Value {
        Value::Struct(values.into())
    }

    fn error_value(message: &str) -> Value {
        Value::Error(ErrorValue {
            message: message.into(),
        })
    }

    #[test]
    fn a_type_value_reads_as_a_query_writes_it() {
        let ints = list_of(type_value("int", true), true);
        let texts = list_of(list_of(type_value("text", false), false), false);

        assert_eq!(type_value("int", false).to_string(), "int");
        assert_eq!(type_value("bool", true).to_string(), "bool?");
        assert_eq!(ints.to_string(), "list(int?)?");
        assert_eq!(texts.to_string(), "list(list(text))");
    }

    #[test]
    fn a_clone_of_a_list_type_value_shares_its_item() {
        let ints = list_of(type_value("int", false), false);

        let clone = ints.clone();

        let (TypeValueKind::List(item), TypeValueKind::List(cloned_item)) = (ints.kind, clone.kind)
        else {
            panic!("both are list types");
        };
        assert!(Arc::ptr_eq(&item, &cloned_item));
    }

    #[test]
    fn floats_are_equal_when_their_bits_are() {
        assert_eq!(Scalar::Float(f64::NAN), Scalar::Float(f64::NAN));
        assert_ne!(Scalar::Float(-0.0), Scalar::Float(0.0));
        assert_ne!(
            list_value(&[Scalar::Float(-0.0).into()]),
            list_value(&[Scalar::Float(0.0).into()])
        );
    }

    #[test]
    fn each_scalar_equals_itself_and_no_other() {
        let scalars = [
            Scalar::Bool(true),
            Scalar::Int(1),
            Scalar::Float(1.0),
            Scalar::Text("1".into()),
            Scalar::Type(type_value("int", false)),
        ];

        for (i, a) in scalars.iter().enumerate() {
            for (j, b) in scalars.iter().enumerate() {
                assert_eq!(a == b, i == j, "{a:?} and {b:?}");
            }
        }
    }

    #[test]
    fn an_error_among_values_is_one_of_them_not_inside_them() {
        let values = [
            list_value(&[error_value("inside")]),
            error_value("first"),
            error_value("second"),
        ];

        let found = error_among(&values).map(|e| &*e.message);

        assert_eq!(found, Some("first"));
        assert_eq!(error_among(&values[..1]), None);
        assert_eq!(error_among(&[]), None);
    }

    #[test]
    fn the_first_error_is_found_in_field_and_element_order() {
        let value = struct_value(&[
            list_value(&[]),
            list_value(&[int_value(1), struct_value(&[error_value("first")])]),
            error_value("second"),
        ]);

        let found = value.first_error().map(|e| &*e.message);

        assert_eq!(found, Some("first"));
        assert_eq!(list_value(&[Value::Null, int_value(1)]).first_error(), None);
    }

    /// Checks `value` against `nql_type`, where `int` is held as an int and
    /// `text` as a text.
    fn check(value: &Value, nql_type: &NqlType) -> Result<(), String> {
        conforms(value, nql_type, &|primitive| match primitive.name() {
            "int" => Representation::Int,
            _ => Representation::Text,
        })
    }

    #[test]
    fn values_of_a_type_conform_to_it() {
        let ints = int().wrap(&[axis()]);
        let row = struct_of(&[("n", optional(int())), ("xs", ints.clone())]);
        let rows = row.wrap(&[axis()]);
        let value = list_value(&[
            struct_value(&[Value::Null, list_value(&[])]),
            struct_value(&[int_value(1), list_value(&[int_value(2), int_value(3)])]),
            struct_value(&[error_value("no n"), error_value("no xs")]),
        ]);
        let empty_struct = struct_of(&[]);

        assert_eq!(check(&value, &rows), Ok(()));
        assert_eq!(check(&list_value(&[]), &ints), Ok(()));
        assert_eq!(check(&struct_value(&[]), &empty_struct), Ok(()));
        assert_eq!(check(&Value::Null, &optional(ints)), Ok(()));
    }

    #[test]
    fn the_core_fixes_how_bool_and_type_are_held() {
        let cases = [
            (PrimitiveType::Bool, Scalar::Bool(true)),
            (PrimitiveType::Type, Scalar::Type(type_value("int", false))),
        ];

        for (primitive_type, scalar) in cases {
            let nql_type = NqlType {
                kind: Kind::Primitive(primitive_type),
                optional: false,
            };

            assert_eq!(check(&scalar.into(), &nql_type), Ok(()));
            assert!(check(&int_value(1), &nql_type).is_err());
        }
    }

    #[test]
    fn each_kind_of_mismatch_is_reported() {
        let ints = int().wrap(&[axis()]);
        let row = struct_of(&[("n", int())]);
        let cases = [
            (Value::Null, int(), "null where the type is not optional"),
            (int_value(1), ints.clone(), "expected a list"),
            (list_value(&[]), row.clone(), "expected a struct"),
            (
                struct_value(&[]),
                row.clone(),
                "0 values in a struct of 1 fields",
            ),
            (
                struct_value(&[int_value(1), int_value(2)]),
                row.clone(),
                "2 values in a struct of 1 fields",
            ),
            (struct_value(&[Value::Null]), row, "n: null where"),
            (list_value(&[int_value(1), Value::Null]), ints, "null where"),
            (int_value(1), primitive("text"), "is not a value of 'text'"),
            (list_value(&[]), int(), "is not a value of 'int'"),
        ];

        for (value, nql_type, expected) in cases {
            let problem = check(&value, &nql_type).expect_err("the value has another type");

            assert!(problem.contains(expected), "{problem}");
        }
    }
}
