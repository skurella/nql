//! Runtime values, literal forms, and the writers of floats and literals.

use std::collections::HashMap;
use std::fmt::Write;
use std::sync::Arc;

use super::decimal::Decimal;
use super::element::PrimitiveType;
use super::time::format_date;
use super::time::Timestamp;

/// A value. A struct holds its fields' values in the order of its type's
/// fields; field names come from the type. A `dynamic` value has `Object`s
/// for its structs, so that it describes itself.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Decimal(Decimal),
    Text(Arc<str>),
    Bytes(Arc<[u8]>),
    /// Days since 1970-01-01.
    Date(i32),
    Timestamp(Timestamp),
    Struct(Vec<Value>),
    List(Vec<Value>),
    /// A type as a value: what the name `int`, `int?` or `list(int)` gives.
    Type(Arc<TypeValue>),
    /// A struct of a `dynamic` value.
    Object(Arc<Object>),
    Error(Arc<str>),
}

/// A hashable form of a value, to group or match rows by their keys.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ValueKey(Form);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Form {
    Null,
    Bool(bool),
    Int(i64),
    Float(u64),
    Decimal(Decimal),
    Text(Arc<str>),
    Bytes(Arc<[u8]>),
    Date(i32),
    Timestamp(Timestamp),
    Type(Arc<TypeValue>),
    Struct(Vec<ValueKey>),
    List(Vec<ValueKey>),
    Object(Vec<(Arc<str>, ValueKey)>),
    Error(Arc<str>),
}

impl ValueKey {
    /// Equal exactly for equal values: structs compare field by field, lists
    /// element by element in order, and every NaN equals every NaN. Numbers
    /// compare by value however they are held, so that dynamic values `1` and
    /// `1.0` are one, and in an object a null entry is as a missing one. What
    /// `group`, `distinct` and `recurse` tell values apart by.
    pub fn exact(value: &Value) -> ValueKey {
        let keys = |items: &[Value]| items.iter().map(ValueKey::exact).collect();
        ValueKey(match value {
            Value::Null => Form::Null,
            Value::Bool(b) => Form::Bool(*b),
            Value::Int(n) => Form::Int(*n),
            Value::Float(x) if x.is_nan() => Form::Float(f64::NAN.to_bits()),
            // An integral float within `i64` is exactly that int; `-0.0` is 0.
            Value::Float(x) if x.fract() == 0.0 && x.abs() < 9.2e18 => Form::Int(*x as i64),
            Value::Float(x) => match Decimal::from_f64(*x) {
                Some(d) => Form::Decimal(d.normalized()),
                None => Form::Float(x.to_bits()),
            },
            Value::Decimal(d) => match d.to_i128().and_then(|n| i64::try_from(n).ok()) {
                Some(n) => Form::Int(n),
                None => Form::Decimal(d.normalized()),
            },
            Value::Text(text) => Form::Text(text.clone()),
            Value::Bytes(bytes) => Form::Bytes(bytes.clone()),
            Value::Date(days) => Form::Date(*days),
            Value::Timestamp(t) => Form::Timestamp(*t),
            Value::Object(object) => {
                let mut entries: Vec<(Arc<str>, ValueKey)> = object
                    .iter()
                    .filter(|(_, value)| !matches!(value, Value::Null))
                    .map(|(key, value)| (Arc::from(key), ValueKey::exact(value)))
                    .collect();
                entries.sort_by(|a, b| a.0.cmp(&b.0));
                Form::Object(entries)
            }
            Value::Type(t) => Form::Type(t.clone()),
            Value::Struct(fields) => Form::Struct(keys(fields)),
            Value::List(items) => Form::List(keys(items)),
            Value::Error(message) => Form::Error(message.clone()),
        })
    }

    /// As `exact`, but equal too for a value of another type that equals this
    /// one: numbers compare by value, and a date as its midnight. What a
    /// relation matches a key against a row's field by.
    pub fn matching(value: &Value) -> ValueKey {
        let number = match value {
            Value::Int(n) => Some(Decimal::from_i128(i128::from(*n))),
            Value::Decimal(d) => Some(*d),
            Value::Float(x) => Decimal::from_f64(*x),
            _ => None,
        };
        if let Some(number) = number {
            return ValueKey(Form::Decimal(number.normalized()));
        }
        match value {
            Value::Date(days) => ValueKey(Form::Timestamp(Timestamp::from_date(*days))),
            other => ValueKey::exact(other),
        }
    }
}

/// The kind of a type as a value: a primitive, or a list of items of a type.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum TypeKind {
    Primitive(PrimitiveType),
    List(Arc<TypeValue>),
    /// `struct(name: T, …)`, the fields in the written order.
    Struct(Vec<(Arc<str>, TypeValue)>),
}

/// A type as a value: its kind and whether a value of it may be null, as in
/// `NqlType`, but without alignments, since a type written in a query belongs
/// to no list. Its text is the type as a query writes it: `int`, `int?`,
/// `list(int?)?`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TypeValue {
    pub kind: TypeKind,
    pub optional: bool,
}

impl std::fmt::Display for TypeValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.kind {
            TypeKind::Primitive(p) => f.write_str(p.qualified_name())?,
            TypeKind::List(item) => write!(f, "list({item})")?,
            TypeKind::Struct(fields) => {
                f.write_str("struct(")?;
                for (index, (name, field)) in fields.iter().enumerate() {
                    let separator = if index > 0 { ", " } else { "" };
                    write!(f, "{separator}{name}: {field}")?;
                }
                f.write_str(")")?;
            }
        }
        if self.optional {
            f.write_str("?")?;
        }
        Ok(())
    }
}

/// An object with more keys than this finds them by hash.
const SEARCHED_KEYS: usize = 16;

/// Keys and their values, in order, each key once.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Object {
    entries: Vec<(Arc<str>, Value)>,
}

impl Object {
    /// The object of these pairs. A key written again takes the later value,
    /// in the place it first had.
    pub fn from_pairs<K: Into<Arc<str>>>(pairs: impl IntoIterator<Item = (K, Value)>) -> Object {
        let pairs = pairs.into_iter();
        let mut entries: Vec<(Arc<str>, Value)> = Vec::with_capacity(pairs.size_hint().0);
        // Where each key is, once there are too many to look through.
        let mut places: Option<HashMap<Arc<str>, usize>> = None;
        for (key, value) in pairs {
            let key: Arc<str> = key.into();
            let place = match &places {
                Some(places) => places.get(&key).copied(),
                None => entries.iter().position(|(other, _)| *other == key),
            };
            if let Some(place) = place {
                entries[place].1 = value;
                continue;
            }
            match &mut places {
                Some(places) => {
                    places.insert(key.clone(), entries.len());
                }
                None if entries.len() == SEARCHED_KEYS => {
                    let all = entries.iter().map(|(key, _)| key.clone());
                    places = Some(all.chain([key.clone()]).zip(0..).collect());
                }
                None => {}
            }
            entries.push((key, value));
        }
        Object { entries }
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        self.entries
            .iter()
            .find(|(k, _)| &**k == key)
            .map(|(_, value)| value)
    }

    pub fn iter(&self) -> impl ExactSizeIterator<Item = (&str, &Value)> {
        self.entries.iter().map(|(key, value)| (&**key, value))
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// The syntactic form of a literal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LiteralForm {
    Int,
    Float,
    Text,
    Bool,
}

/// Python's `repr(float)`: shortest round-trip digits; positional when
/// `1e-4 <= |x| < 1e16` (with `.0` when integral), else exponent form with a
/// sign and at least two exponent digits.
pub fn format_float(x: f64) -> String {
    if x.is_nan() {
        return "nan".to_string();
    }
    if x.is_infinite() {
        return if x < 0.0 { "-inf" } else { "inf" }.to_string();
    }
    let sign = if x.is_sign_negative() { "-" } else { "" };
    if x == 0.0 {
        return format!("{sign}0.0");
    }
    // `{:e}` writes the shortest round-trip digits as `d.ddde<exp>`. Where two
    // candidates of that length are equally close to `x`, it takes the larger
    // and Python the even one; formatting `x` exactly to that many digits
    // rounds half to even, as Python does.
    let shortest = format!("{:e}", x.abs());
    let digit_count =
        shortest.split('e').next().expect("a mantissa").len() - shortest.contains('.') as usize;
    // Exactly rounded to `digit_count` digits, unless that does not round-trip
    // (exact powers of two), in which case the shortest form stands.
    let exact = format!("{:.*e}", digit_count - 1, x.abs());
    let sci = if exact.parse::<f64>() == Ok(x.abs()) {
        exact
    } else {
        shortest
    };
    let (mantissa, exponent) = sci.split_once('e').expect("{:e} has an exponent");
    let exponent: i32 = exponent.parse().expect("exponent is an integer");
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let mut out = String::from(sign);
    if (-4..16).contains(&exponent) {
        if exponent < 0 {
            out.push_str("0.");
            for _ in 0..(-exponent - 1) {
                out.push('0');
            }
            out.push_str(&digits);
        } else {
            let int_len = exponent as usize + 1;
            if digits.len() <= int_len {
                out.push_str(&digits);
                for _ in 0..(int_len - digits.len()) {
                    out.push('0');
                }
                out.push_str(".0");
            } else {
                out.push_str(&digits[..int_len]);
                out.push('.');
                out.push_str(&digits[int_len..]);
            }
        }
    } else {
        out.push_str(&digits[..1]);
        if digits.len() > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        let exp_sign = if exponent < 0 { '-' } else { '+' };
        let _ = write!(out, "e{exp_sign}{:02}", exponent.abs());
    }
    out
}

/// Python's `json.dumps(text, ensure_ascii=False)`.
fn json_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A literal as NQL source writes it, as `tooling/plan_graph.py`'s
/// `_nql_literal`: `true`/`false`, double-quoted text, numbers as Python's
/// `repr`, a type by its name; a decimal by its digits, and bytes, a date and a
/// timestamp as the text that reads as them (a constant taken at such a type).
/// Panics on a value that is not a literal.
pub fn format_literal(value: &Value) -> String {
    match value {
        Value::Bool(true) => "true".to_string(),
        Value::Bool(false) => "false".to_string(),
        Value::Text(text) => json_text(text),
        Value::Int(n) => n.to_string(),
        Value::Float(x) => format_float(*x),
        Value::Type(t) => t.to_string(),
        Value::Decimal(d) => d.to_string(),
        Value::Bytes(bytes) => json_text(&String::from_utf8_lossy(bytes)),
        Value::Date(days) => json_text(&format_date(*days)),
        Value::Timestamp(t) => json_text(&t.format(false)),
        other => panic!("not a literal: {other:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Expected strings come from python3 `repr`.
    #[test]
    fn format_float_matches_python() {
        let cases: &[(f64, &str)] = &[
            (0.1, "0.1"),
            (1.0, "1.0"),
            (-0.0, "-0.0"),
            (1e16, "1e+16"),
            (1e15, "1000000000000000.0"),
            (123456789012345678.0, "1.2345678901234568e+17"),
            (12345678901234567.0, "1.2345678901234568e+16"),
            (1.5e-7, "1.5e-07"),
            (0.0001, "0.0001"),
            (0.00001, "1e-05"),
            (0.00005, "5e-05"),
            (2.5, "2.5"),
            (1e300, "1e+300"),
            (f64::INFINITY, "inf"),
            (f64::NEG_INFINITY, "-inf"),
            (f64::NAN, "nan"),
            (9007199254740993.0, "9007199254740992.0"),
            (5e-324, "5e-324"),
            (1.7976931348623157e308, "1.7976931348623157e+308"),
            (123456.789, "123456.789"),
            (1e22, "1e+22"),
            // Shortest candidates tie: Python takes the even digit.
            (793_097_734_424_056.0 + 0.25, "793097734424056.2"),
            (874_789_834_572_022.0 + 0.25, "874789834572022.2"),
            (0.5, "0.5"),
            // Exact powers of two where the exactly-rounded digits differ.
            (5.960464477539063e-08, "5.960464477539063e-08"),
            (6.189700196426902e+26, "6.189700196426902e+26"),
            (7.678447687145631e-239, "7.678447687145631e-239"),
        ];
        for (x, expected) in cases {
            assert_eq!(format_float(*x), *expected, "{x:e}");
        }
    }

    #[test]
    fn value_stays_small() {
        assert!(std::mem::size_of::<Value>() <= 32);
        assert!(std::mem::size_of::<Decimal>() <= 24);
        assert_eq!(std::mem::align_of::<Decimal>(), 8);
    }

    #[test]
    fn object_keeps_the_first_place_and_the_last_value() {
        let object = Object::from_pairs([
            ("a", Value::Int(1)),
            ("b", Value::Int(2)),
            ("a", Value::Int(3)),
        ]);
        let pairs: Vec<_> = object.iter().collect();
        assert_eq!(pairs, [("a", &Value::Int(3)), ("b", &Value::Int(2))]);
        assert_eq!(object.get("b"), Some(&Value::Int(2)));
        assert_eq!(object.get("c"), None);
        assert_eq!((object.len(), object.is_empty()), (2, false));
        assert!(Object::default().is_empty());
    }

    #[test]
    fn object_of_many_keys() {
        // Around the number of keys that are searched, each key written twice.
        for count in [0, 1, 15, 16, 17, 18, 100] {
            let pairs = (0..count)
                .chain(0..count)
                .enumerate()
                .map(|(at, key)| (key.to_string(), Value::Int(at as i64)));
            let object = Object::from_pairs(pairs);
            let found: Vec<_> = object
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect();
            let wanted: Vec<_> = (0..count)
                .map(|key| (key.to_string(), Value::Int((count + key) as i64)))
                .collect();
            assert_eq!(found, wanted, "{count}");
        }
    }

    #[test]
    fn format_literal_matches_python() {
        assert_eq!(format_literal(&Value::Bool(true)), "true");
        assert_eq!(format_literal(&Value::Bool(false)), "false");
        assert_eq!(format_literal(&Value::Int(-7)), "-7");
        assert_eq!(format_literal(&Value::Float(1000.0)), "1000.0");
        // json.dumps("a\"b\\c\n\r\t\b\f\x01\x1f\x7f é☃😀 ", ensure_ascii=False)
        let text = Value::Text("a\"b\\c\n\r\t\u{8}\u{c}\u{1}\u{1f}\u{7f} é☃😀\u{2028}".into());
        assert_eq!(
            format_literal(&text),
            "\"a\\\"b\\\\c\\n\\r\\t\\b\\f\\u0001\\u001f\u{7f} é☃😀\u{2028}\""
        );
    }
}
