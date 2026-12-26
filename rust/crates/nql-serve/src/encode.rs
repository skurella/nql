//! A value in Postgres's text and binary formats, and the messages that carry
//! rows.

use std::fmt::Write as _;
use std::io;

use nql::types::decimal::Decimal;
use nql::types::domain::{text_form, Domain};
use nql::types::time::{parse_date, Timestamp};
use nql::types::value::Value;
use nql_json::{to_json, Style};

use crate::columns::{Column, PgType, Shape};
use crate::protocol::{put_cstr, put_i16, put_i32, ErrorReply, Out};

/// Days and seconds from 1970-01-01 to Postgres's 2000-01-01.
const EPOCH_DAYS: i32 = 10_957;
const EPOCH_SECONDS: i64 = EPOCH_DAYS as i64 * 86_400;

/// The format codes of a Bind: none, one for all, or one per column.
#[derive(Clone, Debug, Default)]
pub struct Formats(pub Vec<i16>);

impl Formats {
    pub fn binary(&self, column: usize) -> bool {
        match self.0.as_slice() {
            [] => false,
            [all] => *all == 1,
            each => each.get(column) == Some(&1),
        }
    }
}

pub fn row_description(out: &mut Out, shape: &Shape, formats: &Formats) -> io::Result<()> {
    out.message(b'T', |body| {
        put_i16(body, shape.columns.len() as i16);
        for (i, column) in shape.columns.iter().enumerate() {
            put_cstr(body, &column.name);
            put_i32(body, 0); // no table
            put_i16(body, 0); // no column of one
            put_i32(body, column.pg.oid());
            put_i16(body, column.pg.size());
            put_i32(body, column.modifier);
            put_i16(body, formats.binary(i).into());
        }
    })
}

/// A DataRow of `row`.
pub fn data_row(
    out: &mut Out,
    shape: &Shape,
    formats: &Formats,
    row: &Value,
) -> io::Result<Result<(), ErrorReply>> {
    let mut failed = None;
    let mut cells = Vec::new();
    for (i, (column, value)) in shape.columns.iter().zip(shape.cells(row)).enumerate() {
        match value {
            Value::Null => cells.push(None),
            Value::Error(message) => failed = Some(ErrorReply::new("22000", &**message)),
            value if formats.binary(i) => match binary(column, value) {
                Some(bytes) => cells.push(Some(bytes)),
                None => {
                    let message =
                        format!("column \"{}\" has a value with no binary form", column.name);
                    failed = Some(ErrorReply::new("22P03", message));
                }
            },
            value => cells.push(Some(text(column, value).into_bytes())),
        }
    }
    if let Some(error) = failed {
        return Ok(Err(error));
    }
    out.message(b'D', |body| {
        put_i16(body, cells.len() as i16);
        for cell in &cells {
            match cell {
                None => put_i32(body, -1),
                Some(bytes) => {
                    put_i32(body, bytes.len() as i32);
                    body.extend_from_slice(bytes);
                }
            }
        }
    })?;
    Ok(Ok(()))
}

/// The text format of a value that is not null.
pub fn text(column: &Column, value: &Value) -> String {
    if column.pg == PgType::Jsonb {
        return to_json(&column.ty, value, Style::Compact);
    }
    match value {
        Value::Bool(b) => String::from(if *b { "t" } else { "f" }),
        Value::Int(n) => n.to_string(),
        Value::Decimal(d) => d.to_string(),
        Value::Float(x) if x.is_nan() => "NaN".into(),
        Value::Float(x) if x.is_infinite() && *x > 0.0 => "Infinity".into(),
        Value::Float(x) if x.is_infinite() => "-Infinity".into(),
        Value::Float(_) => {
            let bits = if column.pg == PgType::Float4 { 32 } else { 64 };
            text_form(value, &Domain::Float { bits })
        }
        Value::Text(text) => text.to_string(),
        Value::Bytes(bytes) => bytes.iter().fold(String::from("\\x"), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        }),
        Value::Date(_) => text_form(value, &Domain::Date),
        Value::Timestamp(t) => timestamp_text(t, column.pg == PgType::Timestamptz),
        Value::Type(t) => t.to_string(),
        // A value its type does not describe.
        other => to_json(&column.ty, other, Style::Compact),
    }
}

/// `2024-01-02 03:04:05.123456+00`: Postgres's ISO style, to microseconds.
fn timestamp_text(t: &Timestamp, zoned: bool) -> String {
    let micro = t
        .to_micros()
        .map_or(*t, Timestamp::from_micros)
        .format(false);
    let mut text = micro.replacen('T', " ", 1);
    if zoned {
        text.push_str("+00");
    }
    text
}

/// The binary format of a value that is not null, where it is of its column.
fn binary(column: &Column, value: &Value) -> Option<Vec<u8>> {
    let integer = || match value {
        Value::Int(n) => Some(*n),
        Value::Decimal(d) if d.scale() == 0 => d.to_i128()?.try_into().ok(),
        _ => None,
    };
    let float = || match value {
        Value::Float(x) => Some(*x),
        Value::Int(n) => Some(*n as f64),
        Value::Decimal(d) => Some(d.to_f64()),
        _ => None,
    };
    Some(match column.pg {
        PgType::Bool => match value {
            Value::Bool(b) => vec![u8::from(*b)],
            _ => return None,
        },
        PgType::Int2 => i16::try_from(integer()?).ok()?.to_be_bytes().to_vec(),
        PgType::Int4 => i32::try_from(integer()?).ok()?.to_be_bytes().to_vec(),
        PgType::Int8 => integer()?.to_be_bytes().to_vec(),
        PgType::Float4 => (float()? as f32).to_be_bytes().to_vec(),
        PgType::Float8 => float()?.to_be_bytes().to_vec(),
        PgType::Numeric => numeric(&match value {
            Value::Int(n) => Decimal::from_i128((*n).into()),
            Value::Decimal(d) => *d,
            Value::Float(x) => Decimal::from_f64(*x)?,
            _ => return None,
        }),
        PgType::Text | PgType::Varchar => text(column, value).into_bytes(),
        PgType::Bytea => match value {
            Value::Bytes(bytes) => bytes.to_vec(),
            _ => return None,
        },
        PgType::Jsonb => {
            let mut bytes = vec![1]; // jsonb's version
            bytes.extend(text(column, value).into_bytes());
            bytes
        }
        PgType::Date => match value {
            Value::Date(days) => days.checked_sub(EPOCH_DAYS)?.to_be_bytes().to_vec(),
            Value::Text(t) => (parse_date(t)? - EPOCH_DAYS).to_be_bytes().to_vec(),
            _ => return None,
        },
        PgType::Timestamp | PgType::Timestamptz => {
            let t = match value {
                Value::Timestamp(t) => *t,
                Value::Text(t) => Timestamp::parse(t)?.0,
                _ => return None,
            };
            let micros = t.to_micros()?.checked_sub(EPOCH_SECONDS * 1_000_000)?;
            micros.to_be_bytes().to_vec()
        }
    })
}

/// Postgres's binary `numeric`: digits of base 10000 around the point.
fn numeric(d: &Decimal) -> Vec<u8> {
    let scale = d.scale() as usize;
    let digits = d.coefficient().unsigned_abs().to_string();
    let digits = format!("{digits:0>width$}", width = scale + 1);
    let (whole, fraction) = digits.split_at(digits.len() - scale);
    let whole = format!("{whole:0>width$}", width = whole.len().div_ceil(4) * 4);
    let fraction = format!(
        "{fraction:0<width$}",
        width = fraction.len().div_ceil(4) * 4
    );
    let group = |four: &[u8]| {
        four.iter()
            .fold(0i16, |n, digit| n * 10 + i16::from(digit - b'0'))
    };
    let mut groups: Vec<i16> = whole.as_bytes().chunks(4).map(group).collect();
    let mut weight = groups.len() as i16 - 1;
    groups.extend(fraction.as_bytes().chunks(4).map(group));
    let leading = groups.iter().take_while(|g| **g == 0).count();
    groups.drain(..leading);
    weight -= leading as i16;
    while groups.last() == Some(&0) {
        groups.pop();
    }
    if groups.is_empty() {
        weight = 0;
    }
    let sign: u16 = if d.is_negative() { 0x4000 } else { 0 };
    let mut bytes = Vec::new();
    for n in [groups.len() as i16, weight, sign as i16, scale as i16] {
        bytes.extend(n.to_be_bytes());
    }
    for group in groups {
        bytes.extend(group.to_be_bytes());
    }
    bytes
}
