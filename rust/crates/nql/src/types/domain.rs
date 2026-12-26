//! What a primitive type holds (`Domain`) and how it is stored (`Storage`),
//! and the conversions that follow from domains.

use std::sync::Arc;

use super::decimal::{Decimal, MAX_SCALE};
use super::time::{format_date, parse_date, Timestamp};
use super::value::{format_float, format_literal, Value};

/// Which values a type has.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Domain {
    Bool,
    Type,
    Dynamic,
    Integer {
        min: i128,
        max: i128,
    },
    /// Numbers with at most `precision` digits, `scale` of them after the
    /// point.
    Decimal {
        precision: Option<u32>,
        scale: Option<u32>,
    },
    /// 32 or 64 bits; NaN and infinities included.
    Float {
        bits: u8,
    },
    Text {
        max_chars: Option<u32>,
    },
    Bytes {
        max_len: Option<u32>,
    },
    Date,
    /// `digits` of a second kept: 0 to 9.
    Timestamp {
        zoned: bool,
        digits: u8,
    },
    /// One of these texts: a Postgres enum.
    OneOf(Arc<[Arc<str>]>),
    /// Values only their package understands, compared as text: `uuid`.
    Opaque(Arc<str>),
}

/// How many bytes and which form: what a columnar executor, or a file, stores.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Storage {
    Bool,
    Int { bytes: u8 },
    UInt { bytes: u8 },
    Float { bytes: u8 },
    Decimal { bytes: u8 },
    Utf8,
    Bytes,
    FixedBytes(u32),
    Days,
    Instant,
    Dynamic,
}

/// Which values of one domain are in another.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Relation {
    Always,
    Sometimes,
    Never,
}

/// The kinds of domain within which a conversion can be implicit.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Family {
    Number,
    Text,
    Bytes,
    Time,
}

impl Domain {
    fn family(&self) -> Option<Family> {
        match self {
            Domain::Integer { .. } | Domain::Decimal { .. } | Domain::Float { .. } => {
                Some(Family::Number)
            }
            Domain::Text { .. } | Domain::OneOf(_) => Some(Family::Text),
            Domain::Bytes { .. } => Some(Family::Bytes),
            Domain::Date | Domain::Timestamp { .. } => Some(Family::Time),
            Domain::Bool | Domain::Type | Domain::Dynamic | Domain::Opaque(_) => None,
        }
    }
}

// --- Relations ---------------------------------------------------------------

/// The digits an `i128` can have.
const I128_DIGITS: u32 = 39;

fn digits_of(magnitude: u128) -> u32 {
    magnitude.checked_ilog10().map_or(0, |log| log + 1)
}

/// The most digits before and after the point of a decimal domain's values.
fn decimal_limits(precision: Option<u32>, scale: Option<u32>) -> (u32, u32) {
    let integer = match (precision, scale) {
        (None, _) => I128_DIGITS,
        (Some(p), None) => p.min(I128_DIGITS),
        (Some(p), Some(s)) => p.saturating_sub(s).min(I128_DIGITS),
    };
    let fraction = scale.or(precision).unwrap_or(MAX_SCALE).min(MAX_SCALE);
    (integer, fraction)
}

/// The integers a float of `bits` bits holds all of are those up to this.
fn exact_float_limit(bits: u8) -> u128 {
    if bits == 32 {
        1 << 24
    } else {
        1 << 53
    }
}

fn always_if(condition: bool) -> Relation {
    if condition {
        Relation::Always
    } else {
        Relation::Sometimes
    }
}

/// Whether every value of `from` is a value of `to` (`Always`), only some
/// (`Sometimes`: converting is checked per value), or there is no conversion
/// (`Never`). A conversion that changes the form of a value, as a number's
/// text or a date's midnight, is `Sometimes` even where it cannot fail, so
/// that it is never implicit.
pub fn relation(from: &Domain, to: &Domain) -> Relation {
    use Domain as D;
    use Relation::{Never, Sometimes};
    if from == to {
        return Relation::Always;
    }
    match (from, to) {
        (_, D::Dynamic) => Relation::Always,
        (D::Dynamic, _) => Sometimes,
        (D::Type, _) | (_, D::Type) => Never,

        // Numbers.
        (
            D::Integer { min, max },
            D::Integer {
                min: low,
                max: high,
            },
        ) => always_if(low <= min && max <= high),
        (D::Integer { min, max }, D::Decimal { precision, scale }) => {
            let largest = min.unsigned_abs().max(max.unsigned_abs());
            let held = match (precision, scale) {
                (None, None) => true,
                (Some(p), None) => digits_of(largest).max(1) <= *p,
                (_, Some(s)) => {
                    let (integer, _) = decimal_limits(*precision, *scale);
                    let scaled = (*s <= MAX_SCALE)
                        .then(|| largest.checked_mul(10u128.pow(*s)))
                        .flatten();
                    digits_of(largest) <= integer && scaled.is_some_and(|v| v <= i128::MAX as u128)
                }
            };
            always_if(held)
        }
        (D::Integer { min, max }, D::Float { bits }) => {
            let largest = min.unsigned_abs().max(max.unsigned_abs());
            always_if(largest <= exact_float_limit(*bits))
        }
        (
            D::Decimal {
                precision: p,
                scale: s,
            },
            D::Decimal { precision, scale },
        ) => {
            let (integer, fraction) = decimal_limits(*p, *s);
            let held = match (precision, scale) {
                (None, None) => true,
                (Some(limit), None) => {
                    let total = match (p, s) {
                        (None, _) => I128_DIGITS,
                        (Some(p), None) => (*p).min(I128_DIGITS),
                        (Some(_), Some(_)) => integer + fraction,
                    };
                    total <= *limit
                }
                (_, Some(to_scale)) => {
                    let (room, _) = decimal_limits(*precision, *scale);
                    // The coefficient at the target's scale must fit too.
                    let room = room.min(MAX_SCALE.saturating_sub(*to_scale));
                    fraction <= *to_scale && integer <= room
                }
            };
            always_if(held)
        }
        (D::Decimal { precision, scale }, D::Float { bits }) => {
            let (integer, fraction) = decimal_limits(*precision, *scale);
            let largest = 10u128.checked_pow(integer).map(|p| p - 1);
            let exact = largest.is_some_and(|v| v <= exact_float_limit(*bits));
            always_if(fraction == 0 && exact)
        }
        (D::Float { bits }, D::Float { bits: to_bits }) => always_if(bits <= to_bits),
        (D::Float { .. }, D::Integer { .. } | D::Decimal { .. }) => Sometimes,
        (D::Decimal { .. }, D::Integer { .. }) => Sometimes,

        // Texts.
        (D::Text { max_chars }, D::Text { max_chars: limit }) => {
            always_if(fits_limit(*max_chars, *limit))
        }
        (D::OneOf(texts), D::Text { max_chars: limit }) => always_if(
            texts
                .iter()
                .all(|t| limit.is_none_or(|l| t.chars().count() <= l as usize)),
        ),
        (D::OneOf(texts), D::OneOf(others)) => always_if(texts.iter().all(|t| others.contains(t))),
        (D::Text { .. } | D::OneOf(_), _) => Sometimes,

        // Bytes.
        (D::Bytes { max_len }, D::Bytes { max_len: limit }) => {
            always_if(fits_limit(*max_len, *limit))
        }
        (D::Bytes { .. }, D::Text { .. }) => Sometimes,
        (D::Bytes { .. }, _) => Never,

        // Every other scalar has a text form.
        (_, D::Text { .. }) => Sometimes,

        // Times.
        (
            D::Timestamp { zoned, digits },
            D::Timestamp {
                zoned: to_zoned,
                digits: to_digits,
            },
        ) => always_if(zoned == to_zoned && digits <= to_digits),
        (D::Date, D::Timestamp { .. }) | (D::Timestamp { .. }, D::Date) => Sometimes,

        _ => Never,
    }
}

fn fits_limit(length: Option<u32>, limit: Option<u32>) -> bool {
    match (length, limit) {
        (_, None) => true,
        (None, Some(_)) => false,
        (Some(length), Some(limit)) => length <= limit,
    }
}

/// Whether `from` converts to `to` without being asked: every value fits, and
/// the two are numbers, texts, bytes or times alike, or `to` is `dynamic`.
pub fn is_implicit(from: &Domain, to: &Domain) -> bool {
    let alike = from == to
        || *to == Domain::Dynamic
        || (from.family().is_some() && from.family() == to.family());
    alike && relation(from, to) == Relation::Always
}

/// The index of the domain that all of `domains` convert to implicitly: the
/// leftmost of those, or None if there is none.
pub fn common(domains: &[Domain]) -> Option<usize> {
    domains
        .iter()
        .position(|to| domains.iter().all(|from| is_implicit(from, to)))
}

// --- Values ------------------------------------------------------------------

/// The number as a float, if a float of `bits` bits holds it exactly.
fn exact_float(value: &Value, bits: u8) -> Option<f64> {
    let x = match value {
        Value::Float(x) => *x,
        Value::Int(n) => {
            let x = *n as f64;
            (x as i128 == i128::from(*n)).then_some(x)?
        }
        // A float is taken as its shortest decimal.
        Value::Decimal(d) => {
            let x = d.to_f64();
            (Decimal::from_f64(x) == Some(*d)).then_some(x)?
        }
        _ => return None,
    };
    let narrow_enough = bits != 32 || x.is_nan() || f64::from(x as f32) == x;
    narrow_enough.then_some(x)
}

/// The number as an integer, if it is one.
fn exact_integer(value: &Value) -> Option<i128> {
    match value {
        Value::Int(n) => Some(i128::from(*n)),
        Value::Decimal(d) => d.to_i128(),
        // The float's own value; `as` is exact for an integral float in range.
        Value::Float(x) => {
            let in_range = x.abs() < 2f64.powi(127) || *x == -(2f64.powi(127));
            (x.fract() == 0.0 && in_range).then_some(*x as i128)
        }
        _ => None,
    }
}

fn exact_decimal(value: &Value) -> Option<Decimal> {
    match value {
        Value::Int(n) => Some(Decimal::from(*n)),
        Value::Decimal(d) => Some(*d),
        Value::Float(x) => Decimal::from_f64(*x),
        _ => None,
    }
}

/// The decimal as a domain of this precision and scale holds it, if it does:
/// at the domain's scale where it has one.
fn fit_decimal(d: Decimal, precision: Option<u32>, scale: Option<u32>) -> Option<Decimal> {
    let short = d.normalized();
    let digits = digits_of(short.coefficient().unsigned_abs());
    match scale {
        Some(scale) => {
            let integer_digits = digits.saturating_sub(short.scale());
            let too_long = precision.is_some_and(|p| integer_digits > p.saturating_sub(scale));
            if short.scale() > scale || too_long {
                return None;
            }
            short.rescale(scale)
        }
        None => {
            let total = digits.max(short.scale()).max(1);
            precision.is_none_or(|p| total <= p).then_some(d)
        }
    }
}

/// Whether `value` is one of `domain`'s, however it is represented among
/// numbers: `0.9` is in `numeric`, and `41` in `u8`.
pub fn holds(domain: &Domain, value: &Value) -> bool {
    match (domain, value) {
        (Domain::Bool, Value::Bool(_)) => true,
        (Domain::Dynamic, value) => is_self_describing(value),
        (Domain::Integer { min, max }, _) => {
            exact_integer(value).is_some_and(|n| (*min..=*max).contains(&n))
        }
        (Domain::Decimal { precision, scale }, _) => {
            exact_decimal(value).is_some_and(|d| fit_decimal(d, *precision, *scale).is_some())
        }
        (Domain::Float { bits }, _) => exact_float(value, *bits).is_some(),
        (Domain::Text { max_chars }, Value::Text(text)) => {
            max_chars.is_none_or(|limit| text.chars().count() <= limit as usize)
        }
        (Domain::Bytes { max_len }, Value::Bytes(bytes)) => {
            max_len.is_none_or(|limit| bytes.len() <= limit as usize)
        }
        (Domain::Date, Value::Date(_)) => true,
        (Domain::Timestamp { digits, .. }, Value::Timestamp(t)) => t.fraction_digits() <= *digits,
        (Domain::OneOf(texts), Value::Text(text)) => texts.contains(text),
        (Domain::Opaque(_), Value::Text(_)) => true,
        _ => false,
    }
}

fn is_self_describing(value: &Value) -> bool {
    match value {
        Value::Struct(_) | Value::Error(_) => false,
        Value::List(items) => items.iter().all(is_self_describing),
        Value::Object(object) => object.iter().all(|(_, v)| is_self_describing(v)),
        _ => true,
    }
}

/// The domain a self-describing scalar says it has. A timestamp is taken as
/// naive; a null, a list or an object is only `dynamic`.
pub fn natural_domain(value: &Value) -> Domain {
    match value {
        Value::Bool(_) => Domain::Bool,
        Value::Int(_) => Domain::Integer {
            min: i128::from(i64::MIN),
            max: i128::from(i64::MAX),
        },
        Value::Float(_) => Domain::Float { bits: 64 },
        Value::Decimal(_) => Domain::Decimal {
            precision: None,
            scale: None,
        },
        Value::Text(_) => Domain::Text { max_chars: None },
        Value::Bytes(_) => Domain::Bytes { max_len: None },
        Value::Date(_) => Domain::Date,
        Value::Timestamp(_) => Domain::Timestamp {
            zoned: false,
            digits: 9,
        },
        Value::Null
        | Value::Struct(_)
        | Value::List(_)
        | Value::Object(_)
        | Value::Type(_)
        | Value::Error(_) => Domain::Dynamic,
    }
}

/// A scalar of `domain` as text: what a cast to text gives. Bytes that are
/// not UTF-8 show replacement characters. A list or object is written as JSON,
/// for messages.
pub fn text_form(value: &Value, domain: &Domain) -> String {
    match value {
        Value::Null => "null".to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Int(n) => n.to_string(),
        Value::Float(x) if *domain == (Domain::Float { bits: 32 }) && x.is_finite() => {
            // The shortest digits that read back as the same `f32`.
            let shortest = (*x as f32).to_string();
            format_float(shortest.parse().expect("a float's digits"))
        }
        Value::Float(x) => format_float(*x),
        Value::Decimal(d) => d.to_string(),
        Value::Text(text) => text.to_string(),
        Value::Bytes(bytes) => String::from_utf8_lossy(bytes).into_owned(),
        Value::Date(days) => format_date(*days),
        Value::Timestamp(t) => t.format(matches!(domain, Domain::Timestamp { zoned: true, .. })),
        Value::Error(message) => message.to_string(),
        Value::Type(ty) => ty.to_string(),
        Value::Struct(_) | Value::List(_) | Value::Object(_) => json(value),
    }
}

/// A value as JSON, with `", "` and `": "` between items.
fn json(value: &Value) -> String {
    let join = |items: Vec<String>| items.join(", ");
    match value {
        Value::Null | Value::Bool(_) | Value::Int(_) | Value::Float(_) | Value::Decimal(_) => {
            text_form(value, &natural_domain(value))
        }
        Value::Struct(items) | Value::List(items) => {
            format!("[{}]", join(items.iter().map(json).collect()))
        }
        Value::Object(object) => format!(
            "{{{}}}",
            join(
                object
                    .iter()
                    .map(|(key, v)| format!("{}: {}", quote(key), json(v)))
                    .collect()
            )
        ),
        other => quote(&text_form(other, &natural_domain(other))),
    }
}

fn quote(text: &str) -> String {
    format_literal(&Value::Text(text.into()))
}

/// The most characters of a value a message shows.
const SHOWN: usize = 60;

/// A value as a message shows it: a number or bool bare, a text as JSON
/// text, cut after 60 characters.
pub(crate) fn shown(value: &Value, domain: &Domain) -> String {
    let (text, quoted) = match value {
        Value::Text(_) | Value::Bytes(_) | Value::Date(_) | Value::Timestamp(_) => {
            (text_form(value, domain), true)
        }
        _ => (text_form(value, domain), false),
    };
    let (kept, cut) = match text.char_indices().nth(SHOWN) {
        Some((end, _)) => (&text[..end], "..."),
        None => (text.as_str(), ""),
    };
    if quoted {
        format!("{}{cut}", quote(kept))
    } else {
        format!("{kept}{cut}")
    }
}

/// Whether `text` is a number as NQL writes one, with an optional leading `-`.
fn is_number_literal(text: &str) -> bool {
    let unsigned = text.strip_prefix('-').unwrap_or(text);
    !unsigned.starts_with(['+', '-']) && unsigned.parse::<Decimal>() != Err(SYNTAX)
}

const SYNTAX: super::decimal::ParseDecimalError = super::decimal::ParseDecimalError::Syntax;

/// An integer as a domain with these bounds holds it.
fn integer_value(n: i128, min: i128, max: i128) -> Value {
    let narrow = i64::try_from(min).is_ok() && i64::try_from(max).is_ok();
    match i64::try_from(n) {
        Ok(n) if narrow => Value::Int(n),
        _ => Value::Decimal(Decimal::from_i128(n)),
    }
}

/// The nearest float of `bits` bits to a number; None where a finite number
/// is beyond its range.
fn nearest_float(value: &Value, bits: u8) -> Option<f64> {
    let narrow = bits == 32;
    let x = match value {
        Value::Int(n) if narrow => f64::from(*n as f32),
        Value::Int(n) => *n as f64,
        // Read from the digits, so that it is rounded once.
        Value::Decimal(d) if narrow => f64::from(d.to_string().parse::<f32>().ok()?),
        Value::Decimal(d) => d.to_f64(),
        Value::Float(x) if narrow => {
            let y = f64::from(*x as f32);
            (y.is_finite() || !x.is_finite()).then_some(y)?
        }
        Value::Float(x) => *x,
        _ => return None,
    };
    Some(x)
}

/// A text read as a value of `to`.
fn from_text(text: &Arc<str>, to: &Domain) -> Option<Value> {
    match to {
        Domain::Bool => match &**text {
            "true" => Some(Value::Bool(true)),
            "false" => Some(Value::Bool(false)),
            _ => None,
        },
        Domain::Integer { min, max } => {
            if !is_number_literal(text) {
                return None;
            }
            let n = text.parse::<Decimal>().ok()?.to_i128()?;
            (*min..=*max)
                .contains(&n)
                .then(|| integer_value(n, *min, *max))
        }
        Domain::Decimal { precision, scale } => {
            if !is_number_literal(text) {
                return None;
            }
            let d = text.parse::<Decimal>().ok()?;
            fit_decimal(d, *precision, *scale).map(Value::Decimal)
        }
        Domain::Float { bits } => {
            // What `text_form`, Postgres and CSV files write.
            match &*text.to_ascii_lowercase() {
                "nan" => return Some(Value::Float(f64::NAN)),
                "inf" | "infinity" => return Some(Value::Float(f64::INFINITY)),
                "-inf" | "-infinity" => return Some(Value::Float(f64::NEG_INFINITY)),
                _ => {}
            }
            if !is_number_literal(text) {
                return None;
            }
            let x = if *bits == 32 {
                f64::from(text.parse::<f32>().ok()?)
            } else {
                text.parse::<f64>().ok()?
            };
            x.is_finite().then_some(Value::Float(x))
        }
        Domain::Date => parse_date(text).map(Value::Date),
        Domain::Timestamp { zoned, digits } => {
            let (t, offset) = Timestamp::parse(text)?;
            // A naive type has no place for an offset.
            let misplaced = !*zoned && offset.is_some();
            (!misplaced && t.fraction_digits() <= *digits).then_some(Value::Timestamp(t))
        }
        Domain::Bytes { .. } => {
            let value = Value::Bytes(text.as_bytes().into());
            holds(to, &value).then_some(value)
        }
        Domain::Text { .. } | Domain::OneOf(_) | Domain::Opaque(_) => {
            let value = Value::Text(text.clone());
            holds(to, &value).then_some(value)
        }
        Domain::Type | Domain::Dynamic => None,
    }
}

/// `value`, of `from`, as a value of `to`, which is not `dynamic`.
fn converted(value: &Value, from: &Domain, to: &Domain) -> Option<Value> {
    if relation(from, to) == Relation::Never {
        return None;
    }
    match (value, to) {
        (Value::Text(text), _) => from_text(text, to),
        (_, Domain::Text { .. }) => {
            let text = match value {
                Value::Bytes(bytes) => std::str::from_utf8(bytes).ok()?.to_string(),
                Value::Struct(_) | Value::List(_) | Value::Object(_) => return None,
                _ => text_form(value, from),
            };
            let result = Value::Text(text.into());
            holds(to, &result).then_some(result)
        }
        (Value::Bool(_), Domain::Bool) => Some(value.clone()),
        (_, Domain::Integer { min, max }) => {
            let n = exact_integer(value)?;
            (*min..=*max)
                .contains(&n)
                .then(|| integer_value(n, *min, *max))
        }
        (_, Domain::Decimal { precision, scale }) => {
            fit_decimal(exact_decimal(value)?, *precision, *scale).map(Value::Decimal)
        }
        (_, Domain::Float { bits }) => nearest_float(value, *bits).map(Value::Float),
        (Value::Bytes(_), Domain::Bytes { .. }) => holds(to, value).then(|| value.clone()),
        (Value::Date(_), Domain::Date) => Some(value.clone()),
        (Value::Date(days), Domain::Timestamp { .. }) => {
            Some(Value::Timestamp(Timestamp::from_date(*days)))
        }
        (Value::Timestamp(t), Domain::Date) => t.date().map(Value::Date),
        (Value::Timestamp(_), Domain::Timestamp { .. }) => holds(to, value).then(|| value.clone()),
        _ => None,
    }
}

/// A present value of `from`, not an error, as `to` represents it: an integer
/// domain within `i64` holds `Value::Int` and a wider one `Value::Decimal`, a
/// decimal domain holds its scale where it has one. A list or struct is the
/// caller's to convert; `dynamic` keeps the value as it is. The error says
/// that the value cannot be cast to `name`.
pub fn convert(value: &Value, from: &Domain, to: &Domain, name: &str) -> Result<Value, String> {
    let result = match (from, to) {
        (_, Domain::Dynamic) => Some(value.clone()),
        // A dynamic value converts from the type it says it has.
        (Domain::Dynamic, _) => match natural_domain(value) {
            Domain::Dynamic => None,
            natural => converted(value, &natural, to),
        },
        _ => converted(value, from, to),
    };
    result.ok_or_else(|| format!("cannot cast {} to {name}", shown(value, from)))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use Relation::{Always as A, Never as N, Sometimes as S};

    /// xorshift64*, for property tests. The seed is not 0.
    pub(crate) struct Rng(pub u64);

    impl Rng {
        pub(crate) fn next(&mut self) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
        }

        pub(crate) fn below(&mut self, bound: u64) -> u64 {
            self.next() % bound
        }
    }

    const BOOL: Domain = Domain::Bool;
    const DYN: Domain = Domain::Dynamic;
    const TYPE: Domain = Domain::Type;
    const DATE: Domain = Domain::Date;
    const F32: Domain = Domain::Float { bits: 32 };
    const F64: Domain = Domain::Float { bits: 64 };
    const TEXT: Domain = Domain::Text { max_chars: None };
    const BYTES: Domain = Domain::Bytes { max_len: None };
    const I8: Domain = int(-128, 127);
    const U8: Domain = int(0, 255);
    const I32: Domain = int(i32::MIN as i128, i32::MAX as i128);
    const I64: Domain = int(i64::MIN as i128, i64::MAX as i128);
    const U64: Domain = int(0, u64::MAX as i128);
    const I128: Domain = int(i128::MIN, i128::MAX);
    const NUMERIC: Domain = decimal(None, None);
    const NAIVE: Domain = time(false, 6);
    const ZONED: Domain = time(true, 6);
    const NANO: Domain = time(false, 9);

    const fn int(min: i128, max: i128) -> Domain {
        Domain::Integer { min, max }
    }

    const fn decimal(precision: Option<u32>, scale: Option<u32>) -> Domain {
        Domain::Decimal { precision, scale }
    }

    const fn time(zoned: bool, digits: u8) -> Domain {
        Domain::Timestamp { zoned, digits }
    }

    fn chars(max: u32) -> Domain {
        Domain::Text {
            max_chars: Some(max),
        }
    }

    fn one_of(texts: &[&str]) -> Domain {
        Domain::OneOf(texts.iter().map(|&t| Arc::from(t)).collect())
    }

    fn opaque(name: &str) -> Domain {
        Domain::Opaque(Arc::from(name))
    }

    fn samples() -> Vec<Domain> {
        vec![
            BOOL,
            DYN,
            TYPE,
            DATE,
            F32,
            F64,
            TEXT,
            chars(3),
            chars(10),
            BYTES,
            Domain::Bytes { max_len: Some(4) },
            I8,
            U8,
            I32,
            I64,
            U64,
            I128,
            NUMERIC,
            decimal(Some(3), Some(0)),
            decimal(Some(10), Some(2)),
            decimal(Some(12), Some(4)),
            decimal(Some(5), None),
            decimal(None, Some(2)),
            decimal(Some(38), Some(38)),
            decimal(Some(50), None),
            NAIVE,
            ZONED,
            NANO,
            one_of(&["a", "bb"]),
            one_of(&["a", "bb", "cccc"]),
            opaque("uuid"),
            opaque("inet"),
        ]
    }

    #[test]
    fn relations() {
        for (from, to, expected) in [
            (I8, I32, A),
            (I32, I8, S),
            (U8, I8, S),
            (U64, I64, S),
            (U64, I128, A),
            (I64, NUMERIC, A),
            (I32, decimal(Some(10), Some(0)), A),
            (I32, decimal(Some(9), Some(0)), S),
            (I32, decimal(Some(12), Some(2)), A),
            (I32, decimal(Some(11), Some(2)), S),
            (I128, decimal(None, Some(2)), S),
            (I64, decimal(None, Some(2)), A),
            (I32, F64, A),
            (I64, F64, S),
            (I32, F32, S),
            (I8, F32, A),
            (NUMERIC, I64, S),
            (decimal(Some(3), Some(0)), I64, S),
            (decimal(Some(10), Some(2)), NUMERIC, A),
            (decimal(Some(10), Some(2)), decimal(Some(12), Some(4)), A),
            (decimal(Some(12), Some(4)), decimal(Some(10), Some(2)), S),
            (decimal(Some(10), Some(2)), decimal(Some(10), Some(3)), S),
            (NUMERIC, decimal(None, Some(2)), S),
            (NUMERIC, decimal(Some(50), None), A),
            (decimal(Some(5), None), decimal(Some(10), Some(5)), A),
            (decimal(Some(5), None), decimal(Some(9), Some(5)), S),
            (decimal(Some(3), Some(0)), F32, A),
            (decimal(Some(15), Some(0)), F64, A),
            (decimal(Some(16), Some(0)), F64, S),
            (decimal(Some(10), Some(2)), F64, S),
            (F32, F64, A),
            (F64, F32, S),
            (F64, I64, S),
            (F64, NUMERIC, S),
            (chars(3), TEXT, A),
            (TEXT, chars(3), S),
            (chars(3), chars(10), A),
            (one_of(&["a", "bb"]), TEXT, A),
            (one_of(&["a", "cccc"]), chars(3), S),
            (one_of(&["a"]), one_of(&["a", "bb"]), A),
            (one_of(&["a", "bb"]), one_of(&["a"]), S),
            (TEXT, one_of(&["a"]), S),
            (TEXT, BOOL, S),
            (TEXT, I64, S),
            (TEXT, DATE, S),
            (TEXT, BYTES, S),
            (TEXT, TYPE, N),
            (BYTES, TEXT, S),
            (BYTES, I64, N),
            (I64, BYTES, N),
            (BOOL, TEXT, S),
            (I64, TEXT, S),
            (DATE, TEXT, S),
            (opaque("uuid"), TEXT, S),
            (TEXT, opaque("uuid"), S),
            (opaque("uuid"), opaque("inet"), N),
            (TYPE, TEXT, N),
            (BOOL, I64, N),
            (I64, BOOL, N),
            (I64, DATE, N),
            (NAIVE, NANO, A),
            (NANO, NAIVE, S),
            (NAIVE, ZONED, S),
            (DATE, NAIVE, S),
            (NAIVE, DATE, S),
            (I64, DYN, A),
            (TYPE, DYN, A),
            (DYN, I64, S),
        ] {
            assert_eq!(relation(&from, &to), expected, "{from:?} -> {to:?}");
        }
    }

    #[test]
    fn implicit_conversions() {
        for (from, to, expected) in [
            (I32, I64, true),
            (I64, I32, false),
            (I32, F64, true),
            (decimal(Some(10), Some(2)), NUMERIC, true),
            (F32, F64, true),
            (one_of(&["a"]), TEXT, true),
            (TEXT, TEXT, true),
            (I64, TEXT, false),
            (DATE, NAIVE, false),
            (NAIVE, NANO, true),
            (I64, DYN, true),
            (TEXT, DYN, true),
            (DYN, TEXT, false),
            (BOOL, BOOL, true),
        ] {
            assert_eq!(is_implicit(&from, &to), expected, "{from:?} -> {to:?}");
        }
    }

    #[test]
    fn implicit_conversion_is_transitive() {
        let domains = samples();
        for a in &domains {
            assert!(is_implicit(a, a));
            for b in &domains {
                for c in &domains {
                    if is_implicit(a, b) && is_implicit(b, c) {
                        assert!(is_implicit(a, c), "{a:?} -> {b:?} -> {c:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn common_domain() {
        assert_eq!(common(&[I8, I32, U8]), Some(1));
        assert_eq!(common(&[I8, U8]), None);
        assert_eq!(common(&[I64, I64]), Some(0));
        assert_eq!(common(&[I32, NUMERIC, I64]), Some(1));
        assert_eq!(common(&[NUMERIC, decimal(Some(50), None)]), Some(0));
        assert_eq!(common(&[TEXT, DYN, I64]), Some(1));
        assert_eq!(common(&[TEXT, I64]), None);
        assert_eq!(common(&[]), None);
    }

    fn text(t: &str) -> Value {
        Value::Text(t.into())
    }

    fn num(t: &str) -> Value {
        Value::Decimal(t.parse().unwrap())
    }

    fn bytes(b: &[u8]) -> Value {
        Value::Bytes(b.into())
    }

    fn stamp(t: &str) -> Value {
        Value::Timestamp(Timestamp::parse(t).unwrap().0)
    }

    fn date(t: &str) -> Value {
        Value::Date(parse_date(t).unwrap())
    }

    /// The result of a conversion, showing the representation and the scale.
    fn result(value: Value, from: Domain, to: Domain) -> String {
        match convert(&value, &from, &to, "T") {
            Ok(Value::Decimal(d)) => format!("Decimal({d})"),
            Ok(v) => format!("{v:?}"),
            Err(message) => message,
        }
    }

    #[test]
    fn conversions() {
        let int_of = |n| Value::Int(n);
        let float = Value::Float;
        for (value, from, to, expected) in [
            // Integers.
            (int_of(5), I64, I8, "Int(5)"),
            (int_of(200), I64, I8, "cannot cast 200 to T"),
            (int_of(-1), I64, U64, "cannot cast -1 to T"),
            (int_of(5), I64, U64, "Decimal(5)"),
            (
                num("18446744073709551615"),
                U64,
                I64,
                "cannot cast 18446744073709551615 to T",
            ),
            (num("7"), U64, I64, "Int(7)"),
            (float(2.0), F64, I64, "Int(2)"),
            (float(0.5), F64, I64, "cannot cast 0.5 to T"),
            (float(f64::INFINITY), F64, I64, "cannot cast inf to T"),
            (float(f64::NAN), F64, I64, "cannot cast nan to T"),
            (float(2f64.powi(60)), F64, I64, "Int(1152921504606846976)"),
            (num("2.00"), NUMERIC, I64, "Int(2)"),
            (num("2.50"), NUMERIC, I64, "cannot cast 2.50 to T"),
            // Decimals.
            (int_of(5), I64, NUMERIC, "Decimal(5)"),
            (int_of(5), I64, decimal(Some(3), Some(1)), "Decimal(5.0)"),
            (
                int_of(100),
                I64,
                decimal(Some(3), Some(1)),
                "cannot cast 100 to T",
            ),
            (
                num("1.25"),
                NUMERIC,
                decimal(Some(3), Some(1)),
                "cannot cast 1.25 to T",
            ),
            (
                num("1.20"),
                NUMERIC,
                decimal(Some(3), Some(1)),
                "Decimal(1.2)",
            ),
            (float(0.1), F64, NUMERIC, "Decimal(0.1)"),
            (float(0.1), F64, decimal(Some(4), Some(2)), "Decimal(0.10)"),
            (float(1e300), F64, NUMERIC, "cannot cast 1e+300 to T"),
            (
                num("0.001"),
                NUMERIC,
                decimal(Some(3), None),
                "Decimal(0.001)",
            ),
            (
                num("0.0001"),
                NUMERIC,
                decimal(Some(3), None),
                "cannot cast 0.0001 to T",
            ),
            // Floats.
            (
                int_of(9_007_199_254_740_993),
                I64,
                F64,
                "Float(9007199254740992.0)",
            ),
            (num("0.1"), NUMERIC, F64, "Float(0.1)"),
            (num("0.1"), NUMERIC, F32, "Float(0.10000000149011612)"),
            (float(0.1), F64, F32, "Float(0.10000000149011612)"),
            (float(f64::INFINITY), F64, F32, "Float(inf)"),
            (float(1e300), F64, F32, "cannot cast 1e+300 to T"),
            // Texts.
            (text("true"), TEXT, BOOL, "Bool(true)"),
            (text("True"), TEXT, BOOL, "cannot cast \"True\" to T"),
            (text("-12"), TEXT, I64, "Int(-12)"),
            (text("1e3"), TEXT, I64, "Int(1000)"),
            (text("2.0"), TEXT, I64, "Int(2)"),
            (text("2.5"), TEXT, I64, "cannot cast \"2.5\" to T"),
            (text("+1"), TEXT, I64, "cannot cast \"+1\" to T"),
            (text("-+1"), TEXT, I64, "cannot cast \"-+1\" to T"),
            (text(" 1"), TEXT, I64, "cannot cast \" 1\" to T"),
            (text("1.50"), TEXT, NUMERIC, "Decimal(1.50)"),
            (text(".5"), TEXT, F64, "Float(0.5)"),
            (text("-1."), TEXT, F64, "Float(-1.0)"),
            (text("inf"), TEXT, F64, "Float(inf)"),
            (text("infinite"), TEXT, F64, "cannot cast \"infinite\" to T"),
            (text("1e999"), TEXT, F64, "cannot cast \"1e999\" to T"),
            (text("1e-50"), TEXT, F64, "Float(1e-50)"),
            (text("1e300"), TEXT, F64, "Float(1e300)"),
            (text("2026-01-31"), TEXT, DATE, "Date(20484)"),
            (
                text("2026-13-01"),
                TEXT,
                DATE,
                "cannot cast \"2026-13-01\" to T",
            ),
            (text("abc"), TEXT, chars(3), "Text(\"abc\")"),
            (text("ééé"), TEXT, chars(3), "Text(\"ééé\")"),
            (text("abcd"), TEXT, chars(3), "cannot cast \"abcd\" to T"),
            (text("bb"), TEXT, one_of(&["a", "bb"]), "Text(\"bb\")"),
            (
                text("c"),
                TEXT,
                one_of(&["a", "bb"]),
                "cannot cast \"c\" to T",
            ),
            (text("a\"\n"), TEXT, I64, "cannot cast \"a\\\"\\n\" to T"),
            // To text.
            (int_of(-7), I64, TEXT, "Text(\"-7\")"),
            (Value::Bool(true), BOOL, TEXT, "Text(\"true\")"),
            (float(1.0), F64, TEXT, "Text(\"1.0\")"),
            (float(f64::from(0.1f32)), F32, TEXT, "Text(\"0.1\")"),
            (num("1.50"), NUMERIC, TEXT, "Text(\"1.50\")"),
            (int_of(1234), I64, chars(3), "cannot cast 1234 to T"),
            (date("2026-01-31"), DATE, TEXT, "Text(\"2026-01-31\")"),
            (
                stamp("2026-01-31 10:20"),
                NAIVE,
                TEXT,
                "Text(\"2026-01-31T10:20:00\")",
            ),
            (
                stamp("2026-01-31 10:20Z"),
                ZONED,
                TEXT,
                "Text(\"2026-01-31T10:20:00Z\")",
            ),
            (bytes(b"hi"), BYTES, TEXT, "Text(\"hi\")"),
            (bytes(b"\xff"), BYTES, TEXT, "cannot cast \"\u{fffd}\" to T"),
            (text("é"), TEXT, BYTES, "Bytes([195, 169])"),
            (
                text("hello"),
                TEXT,
                Domain::Bytes { max_len: Some(4) },
                "cannot cast \"hello\" to T",
            ),
            // Times.
            (
                date("1970-01-02"),
                DATE,
                NAIVE,
                "Timestamp(Timestamp { secs: 86400, nanos: 0 })",
            ),
            (stamp("1969-12-31 23:00"), NAIVE, DATE, "Date(-1)"),
            (
                stamp("1970-01-01 00:00:01"),
                NAIVE,
                ZONED,
                "Timestamp(Timestamp { secs: 1, nanos: 0 })",
            ),
            (
                stamp("2026-01-31 10:20:30.5"),
                NAIVE,
                time(false, 0),
                "cannot cast \"2026-01-31T10:20:30.5\" to T",
            ),
            (
                text("1970-01-01T01:00+01:00"),
                TEXT,
                ZONED,
                "Timestamp(Timestamp { secs: 0, nanos: 0 })",
            ),
            (
                text("1970-01-01T00:00"),
                TEXT,
                ZONED,
                "Timestamp(Timestamp { secs: 0, nanos: 0 })",
            ),
            (
                text("1970-01-01T00:00Z"),
                TEXT,
                NAIVE,
                "cannot cast \"1970-01-01T00:00Z\" to T",
            ),
            // Dynamic.
            (int_of(3), I64, DYN, "Int(3)"),
            (int_of(3), DYN, I8, "Int(3)"),
            (text("3"), DYN, I8, "Int(3)"),
            (int_of(3), DYN, TEXT, "Text(\"3\")"),
            (Value::Bool(true), DYN, I64, "cannot cast true to T"),
            (
                Value::List(vec![int_of(1), text("a")]),
                DYN,
                I64,
                "cannot cast [1, \"a\"] to T",
            ),
            (
                Value::Object(Arc::new(crate::types::value::Object::from_pairs([(
                    "a",
                    int_of(1),
                )]))),
                DYN,
                TEXT,
                "cannot cast {\"a\": 1} to T",
            ),
            (int_of(1), I64, BOOL, "cannot cast 1 to T"),
            (
                text("1"),
                opaque("inet"),
                opaque("uuid"),
                "cannot cast \"1\" to T",
            ),
        ] {
            let shown = format!("{value:?} {from:?} -> {to:?}");
            assert_eq!(result(value, from, to), expected, "{shown}");
        }
    }

    #[test]
    fn long_texts_are_cut_in_messages() {
        let long = "é".repeat(61);
        assert_eq!(
            result(text(&long), TEXT, I64),
            format!("cannot cast \"{}\"... to T", "é".repeat(60))
        );
        let exact = "x".repeat(60);
        assert_eq!(
            result(text(&exact), TEXT, I64),
            format!("cannot cast \"{exact}\" to T")
        );
    }

    #[test]
    fn membership() {
        assert!(holds(&NUMERIC, &Value::Float(0.9)));
        assert!(holds(&U8, &Value::Int(41)));
        assert!(!holds(&U8, &Value::Int(256)));
        assert!(holds(&U64, &num("18446744073709551615")));
        assert!(holds(&decimal(Some(4), Some(2)), &Value::Float(12.34)));
        assert!(!holds(&decimal(Some(4), Some(2)), &Value::Float(1.234)));
        assert!(holds(&F64, &num("0.1")));
        assert!(!holds(&F64, &num("0.1000000000000000000001")));
        assert!(!holds(&F32, &Value::Float(0.1)));
        assert!(holds(&F32, &Value::Float(0.5)));
        assert!(holds(&F32, &Value::Float(f64::NAN)));
        assert!(!holds(&F64, &Value::Int((1 << 53) + 1)));
        assert!(!holds(&I64, &text("1")));
        assert!(!holds(&TEXT, &Value::Null));
        assert!(holds(&DYN, &Value::List(vec![Value::Null])));
        assert!(!holds(&DYN, &Value::Struct(vec![])));
    }

    /// A value of `domain`, as the domain represents it; None for `type`.
    fn sample(domain: &Domain, rng: &mut Rng) -> Option<Value> {
        let value = match domain {
            Domain::Bool => Value::Bool(rng.below(2) == 0),
            Domain::Type => return None,
            Domain::Dynamic => match rng.below(3) {
                0 => Value::Int(rng.next() as i64),
                1 => text("x"),
                _ => Value::List(vec![Value::Null]),
            },
            Domain::Integer { min, max } => {
                let span = max.wrapping_sub(*min) as u128;
                let any = (u128::from(rng.next()) << 64) | u128::from(rng.next());
                let n = match rng.below(4) {
                    0 => *min,
                    1 => *max,
                    _ => min.wrapping_add((any % span.saturating_add(1)) as i128),
                };
                integer_value(n, *min, *max)
            }
            Domain::Decimal { precision, scale } => {
                let (integer, fraction) = decimal_limits(*precision, *scale);
                // A number of as many digits as the domain may have.
                let length = match (precision, scale) {
                    (None, _) => 38,
                    (Some(p), _) => (*p).min(38),
                };
                let fraction = fraction.min(length);
                let places = match scale {
                    Some(s) => *s,
                    None => rng.below(u64::from(fraction) + 1) as u32,
                };
                let digits = match scale {
                    Some(_) => (integer.min(38 - places) + places).min(38),
                    None => length,
                };
                let digits = if rng.below(2) == 0 {
                    digits
                } else {
                    rng.below(u64::from(digits) + 1) as u32
                };
                let largest = 10i128.pow(digits) - 1;
                let n = match rng.below(3) {
                    0 => largest,
                    1 => -largest,
                    _ => (rng.next() as i128) % (largest + 1),
                };
                Value::Decimal(Decimal::from_parts(n, places).unwrap())
            }
            Domain::Float { bits } => {
                let x = match rng.below(5) {
                    0 => f64::NAN,
                    1 => f64::NEG_INFINITY,
                    2 => f64::MAX,
                    3 => (rng.next() as i64) as f64 / 1024.0,
                    _ => f64::from_bits(rng.next()),
                };
                if *bits == 32 {
                    let narrow = match rng.below(2) {
                        0 => f32::MAX,
                        _ => x as f32,
                    };
                    Value::Float(f64::from(narrow))
                } else {
                    Value::Float(x)
                }
            }
            Domain::Text { max_chars } => {
                let length = max_chars.unwrap_or(20).min(rng.below(21) as u32);
                text(&"é".repeat(length as usize))
            }
            Domain::Bytes { max_len } => {
                let length = max_len.unwrap_or(8).min(rng.below(9) as u32);
                bytes(&vec![0xff; length as usize])
            }
            Domain::Date => Value::Date(rng.next() as i32),
            Domain::Timestamp { digits, .. } => {
                let unit = 10u32.pow(9 - u32::from(*digits));
                Value::Timestamp(Timestamp {
                    secs: (rng.next() as i64) >> 20,
                    nanos: rng.below(1_000_000_000) as u32 / unit * unit,
                })
            }
            Domain::OneOf(texts) => {
                Value::Text(texts[rng.below(texts.len() as u64) as usize].clone())
            }
            Domain::Opaque(_) => text("opaque"),
        };
        Some(value)
    }

    #[test]
    fn what_always_holds_converts() {
        let mut rng = Rng(7);
        let domains = samples();
        for from in &domains {
            for _ in 0..200 {
                let Some(value) = sample(from, &mut rng) else {
                    break;
                };
                assert!(holds(from, &value), "{value:?} in {from:?}");
                for to in &domains {
                    if relation(from, to) != Relation::Always {
                        continue;
                    }
                    let result = convert(&value, from, to, "T");
                    let result =
                        result.unwrap_or_else(|e| panic!("{value:?}: {from:?} -> {to:?}: {e}"));
                    assert!(holds(to, &result), "{result:?} in {to:?}");
                }
            }
        }
    }
}
