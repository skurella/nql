//! Values from their text forms, which changes come in, with the same results
//! as `decode` gives for the binary ones.

use nql::package::prelude::*;
use nql::types::decimal::Decimal;
use nql::types::time::{days_from_civil, Timestamp};
use nql::types::ty::NqlType;
use postgres::types::{Kind as PgKind, Type};

use crate::decode::{error, json, many_dimensions, not_a, LONG_NUMBER, NOT_UTF8};

/// The settings of a session whose texts `value` reads.
pub const SETTINGS: &str =
    "SET datestyle = 'ISO'; SET bytea_output = 'hex'; SET timezone = 'UTC'; \
     SET extra_float_digits = 1";

/// The value of `text`, the output of the type `pg`, which `ty` is in NQL.
pub fn value(pg: &Type, ty: &NqlType, separator: u8, text: &[u8]) -> Value {
    if let PgKind::Domain(base) = pg.kind() {
        return value(base, ty, separator, text);
    }
    match &ty.kind {
        Kind::Struct(record) => composite(pg, record, text),
        Kind::List(list) => match pg.kind() {
            PgKind::Array(item) => array(item, &list.item, separator, text),
            _ => error("a list of a type that is not an array"),
        },
        Kind::Primitive(p) => primitive_value(pg, p, text),
    }
}

fn primitive_value(pg: &Type, ty: &PrimitiveType, text: &[u8]) -> Value {
    if *ty.domain() == Domain::Dynamic {
        return json(text);
    }
    let Ok(text) = std::str::from_utf8(text) else {
        return not_a(NOT_UTF8.0, NOT_UTF8.1);
    };
    let unread = || error(format!("the {} {text}", ty.name()));
    match ty.domain() {
        Domain::Bool => Value::Bool(text == "t"),
        Domain::Integer { .. } => text.parse().map_or_else(|_| unread(), Value::Int),
        Domain::Float { bits: 32 } => text
            .parse::<f32>()
            .map_or_else(|_| unread(), |x| Value::Float(x.into())),
        Domain::Float { .. } => text.parse().map_or_else(|_| unread(), Value::Float),
        Domain::Decimal { .. } => numeric(text),
        Domain::Bytes { .. } => match hex(text) {
            Some(bytes) => Value::Bytes(bytes.into()),
            None => unread(),
        },
        Domain::Date => match text {
            "infinity" | "-infinity" => not_a(text, "date"),
            _ => date(text).map_or_else(unread, Value::Date),
        },
        Domain::Timestamp { .. } => match text {
            "infinity" | "-infinity" => not_a(text, "timestamp"),
            _ => timestamp(text).map_or_else(unread, Value::Timestamp),
        },
        // The cast to text, which the reader reads by, gives an address its
        // mask; the output does not.
        Domain::Opaque(_) if *pg == Type::INET && !text.contains('/') => {
            let mask = if text.contains(':') { 128 } else { 32 };
            Value::Text(format!("{text}/{mask}").into())
        }
        _ => Value::Text(text.into()),
    }
}

/// As the binary form is read: at most 38 digits.
fn numeric(text: &str) -> Value {
    if matches!(text, "NaN" | "Infinity" | "-Infinity") {
        return not_a(text, "numeric");
    }
    match text.parse::<Decimal>() {
        Ok(d) if d.digits() <= 38 && d.scale() <= 38 => Value::Decimal(d),
        _ => not_a(LONG_NUMBER.0, LONG_NUMBER.1),
    }
}

/// `\x00ff`.
fn hex(text: &str) -> Option<Vec<u8>> {
    let digits = text.strip_prefix("\\x")?.as_bytes();
    let digit = |d: u8| char::from(d).to_digit(16);
    digits
        .chunks(2)
        .map(|pair| Some((digit(pair[0])? * 16 + digit(*pair.get(1)?)?) as u8))
        .collect()
}

/// ISO text with a year of any length, and ` BC` after years before 1: the
/// text as `Timestamp::parse` reads it.
fn iso(text: &str) -> Option<String> {
    let (text, before) = match text.strip_suffix(" BC") {
        Some(text) => (text, true),
        None => (text, false),
    };
    let (year, rest) = text.split_once('-')?;
    let year: i64 = year.parse().ok()?;
    let year = if before { 1 - year } else { year };
    Some(match year {
        ..=-1 => format!("-{:04}-{rest}", -year),
        0..=9999 => format!("{year:04}-{rest}"),
        _ => format!("+{year}-{rest}"),
    })
}

fn date(text: &str) -> Option<i32> {
    let text = iso(text)?;
    let mut parts = text.trim_start_matches(['+', '-']).split('-');
    let year: i64 = parts.next()?.parse().ok()?;
    let year = if text.starts_with('-') { -year } else { year };
    let month = parts.next()?.parse().ok()?;
    let day = parts.next()?.parse().ok()?;
    i32::try_from(days_from_civil(year, month, day)).ok()
}

fn timestamp(text: &str) -> Option<Timestamp> {
    Some(Timestamp::parse(&iso(text)?)?.0)
}

/// `{1,NULL,"a \"b\""}`: the elements of an array of one dimension, between
/// the separator of their type: `,`, but `;` for a `box`.
fn array(item: &Type, ty: &NqlType, separator: u8, text: &[u8]) -> Value {
    // Bounds other than 1 come first: `[0:1]={…}`.
    let start = match text.first() {
        Some(b'[') => text.iter().position(|b| *b == b'=').map_or(0, |at| at + 1),
        _ => 0,
    };
    let text = &text[start..];
    let depth = text.iter().take_while(|b| **b == b'{').count();
    if depth > 1 {
        return many_dimensions(depth);
    }
    let Some(inner) = text.strip_prefix(b"{").and_then(|t| t.strip_suffix(b"}")) else {
        return error("an array that cannot be read");
    };
    if inner.is_empty() {
        return Value::List(Vec::new());
    }
    let elements = split(inner, separator).into_iter().map(|part| match part {
        // NULL without quotes is null.
        (part, false) if part.eq_ignore_ascii_case(b"NULL") => Value::Null,
        (part, _) => value(item, ty, b',', &part),
    });
    Value::List(elements.collect())
}

/// `(1,"a,b",)`: the fields of a composite, an empty one without quotes null.
fn composite(pg: &Type, record: &nql::types::element::StructType, text: &[u8]) -> Value {
    let PgKind::Composite(fields) = pg.kind() else {
        return error("a struct of a type that is not composite");
    };
    let Some(inner) = text.strip_prefix(b"(").and_then(|t| t.strip_suffix(b")")) else {
        return error("a composite that cannot be read");
    };
    let parts = split(inner, b',');
    if parts.len() != fields.len() || fields.len() != record.fields.len() {
        return error("a composite whose type has changed");
    }
    let values = parts.into_iter().zip(fields).zip(&record.fields);
    Value::Struct(
        values
            .map(|((part, pg), field)| match part {
                (part, false) if part.is_empty() => Value::Null,
                (part, _) => value(pg.type_(), &field.ty, b',', &part),
            })
            .collect(),
    )
}

/// The parts between separators, unescaped, and whether each was quoted. A
/// backslash takes the next byte as it is, and two quotes within quotes are
/// one.
fn split(text: &[u8], separator: u8) -> Vec<(Vec<u8>, bool)> {
    let mut parts = vec![(Vec::new(), false)];
    let mut quoted = false;
    let mut bytes = text.iter().copied().peekable();
    while let Some(byte) = bytes.next() {
        let part = parts.last_mut().expect("never empty");
        match byte {
            b'\\' => part.0.extend(bytes.next()),
            b'"' if quoted && bytes.peek() == Some(&b'"') => part.0.extend(bytes.next()),
            b'"' => {
                quoted = !quoted;
                part.1 = true;
            }
            byte if byte == separator && !quoted => parts.push((Vec::new(), false)),
            byte => part.0.push(byte),
        }
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_of_any_year() {
        assert_eq!(date("1970-01-02"), Some(1));
        assert_eq!(date("0001-01-01 BC"), date("0000-01-01"));
        assert_eq!(
            date("12000-01-01"),
            Some(days_from_civil(12000, 1, 1) as i32)
        );
        let time = timestamp("1969-12-31 23:59:59.999999+00").unwrap();
        assert_eq!(time, Timestamp::from_micros(-1));
    }

    #[test]
    fn parts_of_arrays_and_composites() {
        let parts: Vec<(Vec<u8>, bool)> = split(br#"a,"b,""c\"",,"""#, b',');
        let texts: Vec<(&[u8], bool)> = parts.iter().map(|p| (p.0.as_slice(), p.1)).collect();
        let wanted: [(&[u8], bool); 4] = [
            (b"a", false),
            (br#"b,"c""#, true),
            (b"", false),
            (b"", true),
        ];
        assert_eq!(texts, wanted);
    }

    #[test]
    fn bytes_and_numbers() {
        assert_eq!(hex("\\x00ff"), Some(vec![0, 255]));
        assert_eq!(numeric("12.50"), Value::Decimal("12.50".parse().unwrap()));
        assert!(matches!(numeric("NaN"), Value::Error(_)));
    }
}
