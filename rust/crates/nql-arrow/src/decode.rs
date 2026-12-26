//! Arrow arrays to NQL values, a column at a time.

use std::fmt::Write;
use std::sync::Arc;

use arrow_array::cast::AsArray;
use arrow_array::types::*;
use arrow_array::{Array, ArrayRef, RecordBatch};
use arrow_schema::{DataType, Field, IntervalUnit, TimeUnit};
use nql::types::decimal::Decimal;
use nql::types::time::Timestamp;
use nql::types::value::{Object, Value};
use serde_json::Value as Json;

use crate::types::is_json;

/// The rows of a batch, each a struct of its columns in the schema's order.
pub fn batch_to_rows(batch: &RecordBatch) -> Vec<Value> {
    let schema = batch.schema();
    let columns = schema.fields().iter().zip(batch.columns());
    let columns = columns.map(|(field, array)| Some(values(field, array)));
    transpose(columns.collect(), batch.num_rows())
}

/// Columns as struct rows; a column that was not read is null in every row.
pub(crate) fn transpose(columns: Vec<Option<Vec<Value>>>, rows: usize) -> Vec<Value> {
    let mut structs: Vec<Vec<Value>> = (0..rows)
        .map(|_| Vec::with_capacity(columns.len()))
        .collect();
    for column in columns {
        match column {
            Some(values) => {
                for (row, value) in structs.iter_mut().zip(values) {
                    row.push(value);
                }
            }
            None => structs.iter_mut().for_each(|row| row.push(Value::Null)),
        }
    }
    structs.into_iter().map(Value::Struct).collect()
}

/// The values of an array, which `field` describes.
pub(crate) fn values(field: &Field, array: &ArrayRef) -> Vec<Value> {
    if is_json(field) {
        return plain(array)
            .into_iter()
            .map(|value| match value {
                Value::Text(text) => parse_json(&text),
                other => other,
            })
            .collect();
    }
    plain(array)
}

fn error(message: impl Into<Arc<str>>) -> Value {
    Value::Error(message.into())
}

/// `value(i)` of each slot that is not null.
fn each(array: &dyn Array, value: impl Fn(usize) -> Value) -> Vec<Value> {
    match array.nulls() {
        None => (0..array.len()).map(value).collect(),
        Some(nulls) => (0..array.len())
            .map(|i| {
                if nulls.is_null(i) {
                    Value::Null
                } else {
                    value(i)
                }
            })
            .collect(),
    }
}

macro_rules! primitive {
    ($array:expr, $type:ty, $value:expr) => {{
        let typed = $array.as_primitive::<$type>();
        each(typed, |i| $value(typed.value(i)))
    }};
}

/// Each list's items: the slice `range(i)` of the child's values.
fn lists(
    array: &dyn Array,
    item: &Field,
    child: &ArrayRef,
    range: impl Fn(usize) -> (usize, usize),
) -> Vec<Value> {
    // Only the part of the child that these lists use.
    let ranges = (0..array.len()).map(&range);
    let start = ranges.clone().map(|r| r.0).min().unwrap_or(0);
    let end = ranges.map(|r| r.0 + r.1).max().unwrap_or(0);
    let items = values(item, &child.slice(start, end.saturating_sub(start)));
    each(array, |i| {
        let (from, length) = range(i);
        Value::List(items[from - start..from - start + length].to_vec())
    })
}

fn structs(array: &dyn Array, fields: &[Arc<Field>], columns: &[ArrayRef]) -> Vec<Value> {
    let columns = fields.iter().zip(columns);
    let columns = columns.map(|(field, column)| Some(values(field, column)));
    let mut rows = transpose(columns.collect(), array.len());
    if let Some(nulls) = array.nulls() {
        for (i, row) in rows.iter_mut().enumerate() {
            if nulls.is_null(i) {
                *row = Value::Null;
            }
        }
    }
    rows
}

fn decimal(coefficient: Option<i128>, precision: u8, scale: i8) -> Value {
    let too_long = || error(format!("a decimal({precision},{scale}) beyond 38 digits"));
    let Some(mut coefficient) = coefficient else {
        return too_long();
    };
    let mut scale = i32::from(scale);
    // A negative scale is a whole number; more than 38 places must be zeros.
    while scale < 0 {
        let Some(tenfold) = coefficient.checked_mul(10) else {
            return too_long();
        };
        coefficient = tenfold;
        scale += 1;
    }
    while scale > 38 {
        if coefficient % 10 != 0 {
            return too_long();
        }
        coefficient /= 10;
        scale -= 1;
    }
    match Decimal::from_parts(coefficient, scale as u32) {
        Some(d) if d.digits() <= 38 => Value::Decimal(d),
        _ => too_long(),
    }
}

fn date_of_millis(millis: i64) -> Value {
    match i32::try_from(millis.div_euclid(86_400_000)) {
        Ok(days) => Value::Date(days),
        Err(_) => error("a date out of range"),
    }
}

/// How many of a unit are in a second, and its digits after the point.
pub(crate) fn per_second(unit: TimeUnit) -> (i64, usize) {
    match unit {
        TimeUnit::Second => (1, 0),
        TimeUnit::Millisecond => (1_000, 3),
        TimeUnit::Microsecond => (1_000_000, 6),
        TimeUnit::Nanosecond => (1_000_000_000, 9),
    }
}

/// `seconds.fraction` with the unit's digits, the sign kept.
fn seconds_text(value: i64, unit: TimeUnit) -> String {
    let (per, digits) = per_second(unit);
    let sign = if value < 0 { "-" } else { "" };
    let magnitude = value.unsigned_abs();
    let mut out = format!("{sign}{}", magnitude / per as u64);
    if digits > 0 {
        let _ = write!(out, ".{:0digits$}", magnitude % per as u64);
    }
    out
}

/// A time of day, `10:20:30.123`.
fn time_text(value: i64, unit: TimeUnit) -> Value {
    let (per, digits) = per_second(unit);
    let seconds = value.div_euclid(per);
    if !(0..86_400).contains(&seconds) {
        return error("a time outside a day");
    }
    let mut out = format!(
        "{:02}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    );
    if digits > 0 {
        let _ = write!(out, ".{:0digits$}", value.rem_euclid(per));
    }
    Value::Text(out.into())
}

fn text(value: String) -> Value {
    Value::Text(value.into())
}

fn times(array: &ArrayRef, unit: TimeUnit) -> Vec<Value> {
    match unit {
        TimeUnit::Second => primitive!(array, Time32SecondType, |v: i32| time_text(v.into(), unit)),
        TimeUnit::Millisecond => {
            primitive!(array, Time32MillisecondType, |v: i32| time_text(
                v.into(),
                unit
            ))
        }
        TimeUnit::Microsecond => {
            primitive!(array, Time64MicrosecondType, |v| time_text(v, unit))
        }
        TimeUnit::Nanosecond => primitive!(array, Time64NanosecondType, |v| time_text(v, unit)),
    }
}

/// A duration as ISO 8601 text, `PT90.500S`.
fn durations(array: &ArrayRef, unit: TimeUnit) -> Vec<Value> {
    let form = |v: i64| {
        let seconds = seconds_text(v, unit);
        match seconds.strip_prefix('-') {
            Some(magnitude) => text(format!("-PT{magnitude}S")),
            None => text(format!("PT{seconds}S")),
        }
    };
    match unit {
        TimeUnit::Second => primitive!(array, DurationSecondType, form),
        TimeUnit::Millisecond => primitive!(array, DurationMillisecondType, form),
        TimeUnit::Microsecond => primitive!(array, DurationMicrosecondType, form),
        TimeUnit::Nanosecond => primitive!(array, DurationNanosecondType, form),
    }
}

/// An interval as ISO 8601 text, `P1M2DT3.000000000S`.
fn intervals(array: &ArrayRef, unit: IntervalUnit) -> Vec<Value> {
    match unit {
        IntervalUnit::YearMonth => primitive!(array, IntervalYearMonthType, |v: i32| {
            text(format!("P{}Y{}M", v / 12, v % 12))
        }),
        IntervalUnit::DayTime => {
            let typed = array.as_primitive::<IntervalDayTimeType>();
            each(typed, |i| {
                let v = typed.value(i);
                let seconds = seconds_text(v.milliseconds.into(), TimeUnit::Millisecond);
                text(format!("P{}DT{seconds}S", v.days))
            })
        }
        IntervalUnit::MonthDayNano => {
            let typed = array.as_primitive::<IntervalMonthDayNanoType>();
            each(typed, |i| {
                let v = typed.value(i);
                let seconds = seconds_text(v.nanoseconds, TimeUnit::Nanosecond);
                text(format!("P{}M{}DT{seconds}S", v.months, v.days))
            })
        }
    }
}

fn timestamps(array: &ArrayRef, unit: TimeUnit) -> Vec<Value> {
    let stamp = Value::Timestamp;
    match unit {
        TimeUnit::Second => primitive!(array, TimestampSecondType, |secs| {
            stamp(Timestamp { secs, nanos: 0 })
        }),
        TimeUnit::Millisecond => {
            primitive!(array, TimestampMillisecondType, |v| stamp(
                Timestamp::from_millis(v)
            ))
        }
        TimeUnit::Microsecond => {
            primitive!(array, TimestampMicrosecondType, |v| stamp(
                Timestamp::from_micros(v)
            ))
        }
        TimeUnit::Nanosecond => {
            primitive!(array, TimestampNanosecondType, |v| stamp(
                Timestamp::from_nanos(v)
            ))
        }
    }
}

/// The values of an array, by its data type alone.
fn plain(array: &ArrayRef) -> Vec<Value> {
    use DataType as D;
    let int = |v: i64| Value::Int(v);
    match array.data_type() {
        D::Null => vec![Value::Null; array.len()],
        D::Boolean => {
            let typed = array.as_boolean();
            each(typed, |i| Value::Bool(typed.value(i)))
        }
        D::Int8 => primitive!(array, Int8Type, |v: i8| int(v.into())),
        D::Int16 => primitive!(array, Int16Type, |v: i16| int(v.into())),
        D::Int32 => primitive!(array, Int32Type, |v: i32| int(v.into())),
        D::Int64 => primitive!(array, Int64Type, int),
        D::UInt8 => primitive!(array, UInt8Type, |v: u8| int(v.into())),
        D::UInt16 => primitive!(array, UInt16Type, |v: u16| int(v.into())),
        D::UInt32 => primitive!(array, UInt32Type, |v: u32| int(v.into())),
        // Past `i64`, so held as a decimal.
        D::UInt64 => primitive!(array, UInt64Type, |v: u64| {
            Value::Decimal(Decimal::from_i128(v.into()))
        }),
        D::Float16 => {
            let typed = array.as_primitive::<Float16Type>();
            each(typed, |i| Value::Float(typed.value(i).to_f64()))
        }
        D::Float32 => primitive!(array, Float32Type, |v: f32| Value::Float(v.into())),
        D::Float64 => primitive!(array, Float64Type, Value::Float),
        D::Decimal32(p, s) => primitive!(array, Decimal32Type, |v: i32| {
            decimal(Some(v.into()), *p, *s)
        }),
        D::Decimal64(p, s) => primitive!(array, Decimal64Type, |v: i64| {
            decimal(Some(v.into()), *p, *s)
        }),
        D::Decimal128(p, s) => {
            primitive!(array, Decimal128Type, |v: i128| decimal(Some(v), *p, *s))
        }
        D::Decimal256(p, s) => {
            let typed = array.as_primitive::<Decimal256Type>();
            each(typed, |i| decimal(typed.value(i).to_i128(), *p, *s))
        }
        D::Utf8 => {
            let typed = array.as_string::<i32>();
            each(typed, |i| Value::Text(typed.value(i).into()))
        }
        D::LargeUtf8 => {
            let typed = array.as_string::<i64>();
            each(typed, |i| Value::Text(typed.value(i).into()))
        }
        D::Utf8View => {
            let typed = array.as_string_view();
            each(typed, |i| Value::Text(typed.value(i).into()))
        }
        D::Binary => {
            let typed = array.as_binary::<i32>();
            each(typed, |i| Value::Bytes(typed.value(i).into()))
        }
        D::LargeBinary => {
            let typed = array.as_binary::<i64>();
            each(typed, |i| Value::Bytes(typed.value(i).into()))
        }
        D::BinaryView => {
            let typed = array.as_binary_view();
            each(typed, |i| Value::Bytes(typed.value(i).into()))
        }
        D::FixedSizeBinary(_) => {
            let typed = array.as_fixed_size_binary();
            each(typed, |i| Value::Bytes(typed.value(i).into()))
        }
        D::Date32 => primitive!(array, Date32Type, Value::Date),
        D::Date64 => primitive!(array, Date64Type, date_of_millis),
        D::Timestamp(unit, _) => timestamps(array, *unit),
        D::Time32(unit) | D::Time64(unit) => times(array, *unit),
        D::Duration(unit) => durations(array, *unit),
        D::Interval(unit) => intervals(array, *unit),
        D::Dictionary(..) => {
            let typed = array.as_any_dictionary();
            let words = plain(typed.values());
            if words.is_empty() {
                return vec![Value::Null; array.len()];
            }
            let keys = typed.normalized_keys();
            each(typed.keys(), |i| words[keys[i]].clone())
        }
        D::List(item) => {
            let typed = array.as_list::<i32>();
            let offsets = typed.value_offsets();
            lists(typed, item, typed.values(), |i| {
                let start = offsets[i] as usize;
                (start, offsets[i + 1] as usize - start)
            })
        }
        D::LargeList(item) => {
            let typed = array.as_list::<i64>();
            let offsets = typed.value_offsets();
            lists(typed, item, typed.values(), |i| {
                let start = offsets[i] as usize;
                (start, offsets[i + 1] as usize - start)
            })
        }
        D::ListView(item) => {
            let typed = array.as_list_view::<i32>();
            lists(typed, item, typed.values(), |i| {
                (typed.value_offset(i) as usize, typed.value_size(i) as usize)
            })
        }
        D::LargeListView(item) => {
            let typed = array.as_list_view::<i64>();
            lists(typed, item, typed.values(), |i| {
                (typed.value_offset(i) as usize, typed.value_size(i) as usize)
            })
        }
        D::FixedSizeList(item, size) => {
            let typed = array.as_fixed_size_list();
            let size = *size as usize;
            lists(typed, item, typed.values(), |i| {
                (typed.value_offset_at(i) as usize, size)
            })
        }
        D::Map(entries, _) => {
            let typed = array.as_map();
            let offsets = typed.value_offsets();
            let child: ArrayRef = Arc::new(typed.entries().clone());
            lists(typed, entries, &child, |i| {
                let start = offsets[i] as usize;
                (start, offsets[i + 1] as usize - start)
            })
        }
        D::Struct(fields) => structs(array, fields, array.as_struct().columns()),
        other => vec![error(format!("Arrow type {other} is not supported")); array.len()],
    }
}

/// The dynamic value a JSON text is.
fn parse_json(text: &str) -> Value {
    match serde_json::from_str::<Json>(text) {
        Ok(json) => dynamic(json),
        Err(problem) => error(format!("not JSON: {problem}")),
    }
}

fn dynamic(json: Json) -> Value {
    match json {
        Json::Null => Value::Null,
        Json::Bool(b) => Value::Bool(b),
        Json::Number(n) => match (n.as_i64(), n.as_u64()) {
            (Some(n), _) => Value::Int(n),
            (None, Some(n)) => Value::Decimal(Decimal::from_i128(n.into())),
            (None, None) => Value::Float(n.as_f64().unwrap_or(f64::NAN)),
        },
        Json::String(s) => Value::Text(s.into()),
        Json::Array(items) => Value::List(items.into_iter().map(dynamic).collect()),
        Json::Object(entries) => Value::Object(Arc::new(Object::from_pairs(
            entries.into_iter().map(|(k, v)| (k, dynamic(v))),
        ))),
    }
}
