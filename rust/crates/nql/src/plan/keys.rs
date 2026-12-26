//! How the keys of a link or a keyed lookup meet the fields they are compared
//! with: exactly as `target[field = key]` does. A reader compares values of its
//! own field's type, so a key is converted to that type where the conversion
//! loses nothing; where it cannot be, the pairs are found here, in memory.

use crate::stdlib::derived::equatable;
use crate::types::decimal::Decimal;
use crate::types::domain::{holds, Domain};
use crate::types::element::PrimitiveType;
use crate::types::time::Timestamp;
use crate::types::value::{Value, ValueKey};

fn is_time(ty: &PrimitiveType) -> bool {
    matches!(ty.domain(), Domain::Date | Domain::Timestamp { .. })
}

fn is_float(ty: &PrimitiveType) -> bool {
    matches!(ty.domain(), Domain::Float { .. })
}

/// Whether `=` takes a value of each type.
pub(crate) fn comparable_by_eq(a: &PrimitiveType, b: &PrimitiveType) -> bool {
    let apart = is_time(a) && is_time(b) && super::derive::common_primitive(&[a, b]).is_none();
    equatable(a, b) && !apart
}

/// Whether a reader of a field of `field` can be asked for the rows of keys of
/// `key`: not where several of its values equal one key, as decimals equal a
/// float.
pub(crate) fn keyed(key: &PrimitiveType, field: &PrimitiveType) -> bool {
    let decimal = matches!(field.domain(), Domain::Decimal { .. });
    !(is_float(key) && decimal)
}

/// The value of `field` that equals `key`, or None where there is none.
pub(crate) fn converted(key: &Value, field: &PrimitiveType) -> Option<Value> {
    let value = match (field.domain(), key) {
        (Domain::Integer { .. }, Value::Float(x)) => {
            // Past 2^53 a float equals several ints.
            let integral = x.fract() == 0.0 && x.abs() < 9_007_199_254_740_992.0;
            integral.then_some(Value::Int(*x as i64))?
        }
        (Domain::Integer { .. }, Value::Decimal(d)) => {
            let n = i64::try_from(d.to_i128()?).ok()?;
            Value::Int(n)
        }
        (Domain::Float { bits }, _) => {
            let x = match key {
                Value::Int(n) => *n as f64,
                Value::Float(x) => *x,
                Value::Decimal(d) => d.to_f64(),
                _ => return None,
            };
            let narrowed = *bits == 32 && f64::from(x as f32) != x;
            if x.is_nan() || narrowed {
                return None;
            }
            Value::Float(x)
        }
        (Domain::Decimal { .. }, Value::Int(n)) => Value::Decimal(Decimal::from(*n)),
        (Domain::Date, Value::Timestamp(t)) => {
            let midnight = t.secs.rem_euclid(86_400) == 0 && t.nanos == 0;
            midnight.then_some(Value::Date(t.secs.div_euclid(86_400) as i32))?
        }
        (Domain::Timestamp { .. }, Value::Date(days)) => {
            Value::Timestamp(Timestamp::from_date(*days))
        }
        _ => key.clone(),
    };
    holds(field.domain(), &value).then_some(value)
}

/// What a value is paired by in memory, where `as_float` says that one of the
/// two compared is a float, so both are compared as floats. None for a value
/// that equals nothing: a null, a NaN, an error.
pub(crate) fn matched(value: &Value, as_float: bool) -> Option<ValueKey> {
    let number = match value {
        Value::Null | Value::Error(_) => return None,
        Value::Float(x) if x.is_nan() => return None,
        Value::Int(n) if as_float => *n as f64,
        Value::Decimal(d) if as_float => d.to_f64(),
        Value::Float(x) if as_float => *x,
        other => return Some(ValueKey::matching(other)),
    };
    // `-0.0` equals `0.0`.
    let number = if number == 0.0 { 0.0 } else { number };
    Some(ValueKey::exact(&Value::Text(
        format!("{:x}", number.to_bits()).into(),
    )))
}

/// Whether `matched` compares a pair of these types as floats.
pub(crate) fn as_floats(a: &PrimitiveType, b: &PrimitiveType) -> bool {
    is_float(a) || is_float(b)
}
