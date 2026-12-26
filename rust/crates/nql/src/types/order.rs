//! The one order of the values of a type, which `< <= > >=`, `min`, `max` and
//! `sort` (and so `desc`) all compare by: numbers by magnitude, whatever they
//! are held as (NaN after every other float), texts by code point, those of a
//! one-of type by the place they are declared at, `false` before `true`, dates
//! and timestamps by time, structs field by field, and null after every
//! present value. Opaque values (`uuid`, `inet`, a duration) are held as text
//! whose order means nothing: they are equal or not, and have no order.
//!
//! The one difference: `< <= > >=` answer false where a float is NaN, as
//! floats do in the reference.

use std::cmp::Ordering;
use std::sync::Arc;

use super::decimal::Decimal;
use super::domain::Domain;
use super::time::Timestamp;
use super::value::Value;

/// How the present values of one type compare.
#[derive(Clone, Debug)]
pub enum Order {
    /// By the value.
    Value,
    /// By the place among the texts of a one-of type.
    Listed(Arc<[Arc<str>]>),
    /// Field by field.
    Fields(Vec<Order>),
}

impl Order {
    /// The order of a primitive's values, or None where they have none: types,
    /// `dynamic` and opaque values.
    pub fn of(domain: &Domain) -> Option<Order> {
        match domain {
            Domain::Type | Domain::Dynamic | Domain::Opaque(_) => None,
            Domain::OneOf(texts) => Some(Order::Listed(texts.clone())),
            _ => Some(Order::Value),
        }
    }
}

/// The order of two values of one type.
pub fn compare(a: &Value, b: &Value, order: &Order) -> Ordering {
    match (a, b) {
        (Value::Null, Value::Null) => Ordering::Equal,
        (Value::Null, _) => Ordering::Greater,
        (_, Value::Null) => Ordering::Less,
        _ => match order {
            Order::Value => compare_present(a, b),
            Order::Listed(texts) => {
                let place = |value: &Value| {
                    let Value::Text(text) = value else {
                        panic!("{value:?} is not a text");
                    };
                    texts.iter().position(|t| t == text)
                };
                place(a).cmp(&place(b))
            }
            Order::Fields(orders) => {
                let (Value::Struct(a), Value::Struct(b)) = (a, b) else {
                    panic!("{a:?} and {b:?} are not structs");
                };
                orders
                    .iter()
                    .zip(a.iter().zip(b))
                    .map(|(order, (a, b))| compare(a, b, order))
                    .find(|ordering| ordering.is_ne())
                    .unwrap_or(Ordering::Equal)
            }
        },
    }
}

/// The order of two present scalars by their values. Two numbers may be held
/// differently; with a float both are compared as floats. A date is the
/// timestamp of its midnight.
pub fn compare_present(a: &Value, b: &Value) -> Ordering {
    use Value as V;
    let float = |value: &Value| match value {
        V::Int(n) => *n as f64,
        V::Float(x) => *x,
        V::Decimal(d) => d.to_f64(),
        other => panic!("{other:?} is not a number"),
    };
    let decimal = |value: &Value| match value {
        V::Int(n) => Decimal::from(*n),
        V::Decimal(d) => *d,
        other => panic!("cannot order {other:?}"),
    };
    let time = |value: &Value| match value {
        V::Date(days) => Timestamp::from_date(*days),
        V::Timestamp(t) => *t,
        other => panic!("{other:?} is not a time"),
    };
    match (a, b) {
        (V::Bool(a), V::Bool(b)) => a.cmp(b),
        (V::Int(a), V::Int(b)) => a.cmp(b),
        // NaN equals itself and comes after every other float; `-0.0` equals
        // `0.0`.
        (V::Float(_), _) | (_, V::Float(_)) => {
            let (a, b) = (float(a), float(b));
            a.partial_cmp(&b)
                .unwrap_or_else(|| a.is_nan().cmp(&b.is_nan()))
        }
        // UTF-8 bytes order as code points do.
        (V::Text(a), V::Text(b)) => a.cmp(b),
        (V::Bytes(a), V::Bytes(b)) => a.cmp(b),
        (V::Date(_) | V::Timestamp(_), _) => time(a).cmp(&time(b)),
        _ => decimal(a).cmp(&decimal(b)),
    }
}
