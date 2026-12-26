//! Values from the binary protocol.

use std::error::Error;

use nql::package::prelude::*;
use nql::types::decimal::Decimal;
use nql::types::time::Timestamp;
use nql::types::value::Object;
use postgres::types::{FromSql, Kind, Type};

/// The bytes of a column of any type; None for null.
pub struct Raw<'a>(pub Option<&'a [u8]>);

impl<'a> FromSql<'a> for Raw<'a> {
    fn from_sql(
        _: &Type,
        raw: &'a [u8],
    ) -> std::result::Result<Self, Box<dyn Error + Sync + Send>> {
        Ok(Raw(Some(raw)))
    }

    fn from_sql_null(_: &Type) -> std::result::Result<Self, Box<dyn Error + Sync + Send>> {
        Ok(Raw(None))
    }

    fn accepts(_: &Type) -> bool {
        true
    }
}

/// Days and seconds from 1970-01-01 to Postgres's epoch, 2000-01-01.
const EPOCH_DAYS: i32 = 10_957;
const EPOCH_SECONDS: i64 = 946_684_800;

struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, n: usize) -> &'a [u8] {
        let (taken, rest) = self.0.split_at(n);
        self.0 = rest;
        taken
    }

    fn array<const N: usize>(&mut self) -> [u8; N] {
        self.take(N).try_into().expect("the length asked for")
    }

    fn int2(&mut self) -> i16 {
        i16::from_be_bytes(self.array())
    }

    fn int4(&mut self) -> i32 {
        i32::from_be_bytes(self.array())
    }

    /// A length, then that many bytes; a length of -1 is null.
    fn field(&mut self) -> Option<&'a [u8]> {
        let length = self.int4();
        (length >= 0).then(|| self.take(length as usize))
    }
}

fn error(message: impl Into<String>) -> Value {
    Value::Error(message.into().into())
}

fn text(raw: &[u8]) -> Value {
    match std::str::from_utf8(raw) {
        Ok(text) => Value::Text(text.into()),
        Err(_) => error("a text that is not UTF-8"),
    }
}

/// The value of `raw`, of the type `ty`, which is one that `types` maps to
/// something read in binary.
pub fn decode(ty: &Type, raw: Option<&[u8]>) -> Value {
    let Some(raw) = raw else {
        return Value::Null;
    };
    match ty.kind() {
        Kind::Domain(base) => return decode(base, Some(raw)),
        Kind::Enum(_) => return text(raw),
        Kind::Array(item) => return array(item, raw),
        Kind::Composite(fields) => {
            let mut bytes = Bytes(raw);
            let count = bytes.int4();
            let values = fields.iter().take(count as usize).map(|field| {
                bytes.int4(); // the field's type
                decode(field.type_(), bytes.field())
            });
            return Value::Struct(values.collect());
        }
        _ => {}
    }
    let mut bytes = Bytes(raw);
    match *ty {
        Type::BOOL => Value::Bool(raw[0] != 0),
        Type::INT2 => Value::Int(bytes.int2().into()),
        Type::INT4 => Value::Int(bytes.int4().into()),
        Type::INT8 => Value::Int(i64::from_be_bytes(bytes.array())),
        Type::FLOAT4 => Value::Float(f32::from_be_bytes(bytes.array()).into()),
        Type::FLOAT8 => Value::Float(f64::from_be_bytes(bytes.array())),
        Type::NUMERIC => numeric(raw),
        Type::BYTEA => Value::Bytes(raw.into()),
        Type::DATE => match bytes.int4() {
            i32::MAX => error("the date infinity"),
            i32::MIN => error("the date -infinity"),
            days => days
                .checked_add(EPOCH_DAYS)
                .map_or_else(|| error("a date out of range"), Value::Date),
        },
        Type::TIMESTAMP | Type::TIMESTAMPTZ => match i64::from_be_bytes(bytes.array()) {
            i64::MAX => error("the timestamp infinity"),
            i64::MIN => error("the timestamp -infinity"),
            micros => {
                let mut t = Timestamp::from_micros(micros);
                t.secs += EPOCH_SECONDS;
                Value::Timestamp(t)
            }
        },
        Type::UUID => {
            let mut hex: String = raw.iter().map(|b| format!("{b:02x}")).collect();
            for at in [20, 16, 12, 8] {
                hex.insert(at, '-');
            }
            Value::Text(hex.into())
        }
        Type::JSON => json(raw),
        // A version byte comes first.
        Type::JSONB => json(&raw[1..]),
        _ => text(raw),
    }
}

/// Lists hold their elements; an array of several dimensions has no list.
fn array(item: &Type, raw: &[u8]) -> Value {
    let mut bytes = Bytes(raw);
    let dimensions = bytes.int4();
    bytes.int4(); // whether there are nulls
    bytes.int4(); // the element's type
    match dimensions {
        0 => Value::List(Vec::new()),
        1 => {
            let length = bytes.int4();
            bytes.int4(); // the lower bound
            let items = (0..length).map(|_| decode(item, bytes.field()));
            Value::List(items.collect())
        }
        n => error(format!("an array of {n} dimensions")),
    }
}

/// Base-10000 digits, the first of weight `10000^weight`.
fn numeric(raw: &[u8]) -> Value {
    let mut bytes = Bytes(raw);
    let count = bytes.int2();
    let weight = i32::from(bytes.int2());
    let sign = bytes.int2() as u16;
    let scale = bytes.int2() as u16 as usize;
    match sign {
        0 | 0x4000 => {}
        0xC000 => return error("the numeric NaN"),
        0xD000 => return error("the numeric Infinity"),
        _ => return error("the numeric -Infinity"),
    }
    let digits: Vec<i16> = (0..count).map(|_| bytes.int2()).collect();
    let digit = |i: i32| {
        usize::try_from(i)
            .ok()
            .and_then(|i| digits.get(i))
            .copied()
            .unwrap_or(0)
    };
    let too_long = || error("a numeric of more than 38 digits");
    if weight > 10 || scale > 38 {
        return too_long();
    }
    let mut number = String::from(if sign == 0x4000 { "-" } else { "" });
    number.push('0');
    for i in 0..=weight {
        number.push_str(&format!("{:04}", digit(i)));
    }
    if scale > 0 {
        let mut fraction = String::new();
        let mut i = weight + 1;
        while fraction.len() < scale {
            fraction.push_str(&format!("{:04}", digit(i)));
            i += 1;
        }
        number.push('.');
        number.push_str(&fraction[..scale]);
    }
    match number.parse::<Decimal>() {
        Ok(d) if d.digits() <= 38 => Value::Decimal(d),
        _ => too_long(),
    }
}

fn json(raw: &[u8]) -> Value {
    match serde_json::from_slice(raw) {
        Ok(value) => dynamic(value),
        Err(e) => error(format!("JSON that cannot be read: {e}")),
    }
}

fn dynamic(value: serde_json::Value) -> Value {
    use serde_json::Value as Json;
    match value {
        Json::Null => Value::Null,
        Json::Bool(b) => Value::Bool(b),
        Json::Number(n) => match (n.as_i64(), n.as_u64(), n.as_f64()) {
            (Some(n), _, _) => Value::Int(n),
            (None, Some(n), _) => Value::Decimal(Decimal::from_i128(n.into())),
            (None, None, Some(x)) => Value::Float(x),
            _ => error(format!("the number {n}")),
        },
        Json::String(s) => Value::Text(s.into()),
        Json::Array(items) => Value::List(items.into_iter().map(dynamic).collect()),
        Json::Object(entries) => {
            let pairs = entries.into_iter().map(|(k, v)| (k, dynamic(v)));
            Value::Object(std::sync::Arc::new(Object::from_pairs(pairs)))
        }
    }
}
