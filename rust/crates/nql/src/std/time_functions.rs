//! Functions of dates and timestamps. A zoned timestamp is read in UTC.
//!
//! A timestamp's value is a `Value::Timestamp`, or, in a JSON catalog, its
//! ISO text; a function that gives a time back keeps the form it was given.

use std::sync::Arc;

use crate::plan::functions::{
    derived_from, DeriveSignature, Doc, ScalarFunction, ScalarKernel, Signature,
};
use crate::types::domain::Domain;
use crate::types::element::PrimitiveType;
use crate::types::time::{TimeUnit, Timestamp};
use crate::types::value::Value;

use super::text::{is_int, is_text};
use super::types::{int, text, timestamp};

const RANGE: &str = "the date is out of range";

fn date_type() -> PrimitiveType {
    PrimitiveType::new("date")
}

fn is_time(p: &PrimitiveType) -> bool {
    matches!(p.domain(), Domain::Date | Domain::Timestamp { .. })
}

fn is_timestamp(p: &PrimitiveType) -> bool {
    matches!(p.domain(), Domain::Timestamp { .. })
}

fn instant(value: &Value) -> Result<Timestamp, String> {
    match value {
        Value::Date(days) => Ok(Timestamp::from_date(*days)),
        Value::Timestamp(t) => Ok(*t),
        Value::Text(text) => Timestamp::parse(text)
            .map(|(t, _)| t)
            .ok_or_else(|| format!("not a timestamp: {text:?}")),
        other => panic!("{other:?} is not a time"),
    }
}

/// `t` in the form of `like`.
fn in_form_of(like: &Value, t: Timestamp) -> Result<Value, String> {
    Ok(match like {
        Value::Date(_) => Value::Date(t.date().ok_or(RANGE)?),
        Value::Timestamp(_) => Value::Timestamp(t),
        Value::Text(text) => {
            let zoned = Timestamp::parse(text).is_some_and(|(_, offset)| offset.is_some());
            Value::Text(t.format(zoned).into())
        }
        other => panic!("{other:?} is not a time"),
    })
}

fn int_of(value: &Value) -> i64 {
    match value {
        Value::Int(n) => *n,
        other => panic!("{other:?} is not an int"),
    }
}

/// The unit a text names.
fn unit_of(value: &Value) -> Result<TimeUnit, String> {
    let Value::Text(name) = value else {
        panic!("{value:?} is not a unit");
    };
    Ok(match &**name {
        "year" => TimeUnit::Year,
        "quarter" => TimeUnit::Quarter,
        "month" => TimeUnit::Month,
        "week" => TimeUnit::Week,
        "day" => TimeUnit::Day,
        "hour" => TimeUnit::Hour,
        "minute" => TimeUnit::Minute,
        "second" => TimeUnit::Second,
        other => {
            return Err(format!(
                "unknown unit {other:?}: one of year, quarter, month, week, day, hour, \
                 minute, second"
            ))
        }
    })
}

fn check_unit(literals: &[Option<&Value>]) -> Result<(), String> {
    match literals.get(1) {
        Some(Some(unit @ Value::Text(_))) => unit_of(unit).map(|_| ()),
        _ => Ok(()),
    }
}

/// `t` moved by `amount` times `seconds`; its year stays within a date's.
fn shifted(t: Timestamp, amount: i64, seconds: i64) -> Result<Timestamp, String> {
    let moved = amount
        .checked_mul(seconds)
        .and_then(|delta| t.checked_add_seconds(delta))
        .ok_or(RANGE)?;
    moved.date().ok_or(RANGE)?;
    Ok(moved)
}

fn date(a: &[&Value]) -> Result<Value, String> {
    Ok(Value::Date(instant(a[0])?.date().ok_or(RANGE)?))
}

fn year(a: &[&Value]) -> Result<Value, String> {
    Ok(Value::Int(instant(a[0])?.year()))
}

fn quarter(a: &[&Value]) -> Result<Value, String> {
    Ok(Value::Int(i64::from((instant(a[0])?.month() - 1) / 3 + 1)))
}

fn month(a: &[&Value]) -> Result<Value, String> {
    Ok(Value::Int(i64::from(instant(a[0])?.month())))
}

fn day(a: &[&Value]) -> Result<Value, String> {
    Ok(Value::Int(i64::from(instant(a[0])?.day())))
}

fn hour(a: &[&Value]) -> Result<Value, String> {
    Ok(Value::Int(i64::from(instant(a[0])?.hour())))
}

fn minute(a: &[&Value]) -> Result<Value, String> {
    Ok(Value::Int(i64::from(instant(a[0])?.minute())))
}

fn second(a: &[&Value]) -> Result<Value, String> {
    Ok(Value::Int(i64::from(instant(a[0])?.second())))
}

fn weekday(a: &[&Value]) -> Result<Value, String> {
    Ok(Value::Int(i64::from(instant(a[0])?.weekday())))
}

fn truncate(a: &[&Value]) -> Result<Value, String> {
    in_form_of(a[0], instant(a[0])?.truncate(unit_of(a[1])?))
}

fn add_days(a: &[&Value]) -> Result<Value, String> {
    in_form_of(a[0], shifted(instant(a[0])?, int_of(a[1]), 86_400)?)
}

fn add_seconds(a: &[&Value]) -> Result<Value, String> {
    in_form_of(a[0], shifted(instant(a[0])?, int_of(a[1]), 1)?)
}

fn epoch(a: &[&Value]) -> Result<Value, String> {
    Ok(Value::Int(instant(a[0])?.secs))
}

/// Whole seconds from the first to the second, toward zero.
fn seconds_between(a: &[&Value]) -> Result<Value, String> {
    let (from, to) = (instant(a[0])?, instant(a[1])?);
    let nanos = |t: Timestamp| i128::from(t.secs) * 1_000_000_000 + i128::from(t.nanos);
    i64::try_from((nanos(to) - nanos(from)) / 1_000_000_000)
        .map(Value::Int)
        .map_err(|_| RANGE.to_string())
}

fn declare(
    name: &str,
    signatures: Vec<Signature<ScalarKernel>>,
    derived: DeriveSignature,
    summary: &'static str,
    example: &'static str,
) -> ScalarFunction {
    let mut function = ScalarFunction::new(name, signatures, false);
    function.derived = Some(derived);
    function.doc = Some(Doc { summary, example });
    function
}

/// A function of one time, giving an int.
macro_rules! part {
    ($name:ident, $summary:literal, $example:literal) => {
        declare(
            stringify!($name),
            vec![Signature::new(
                &[("time", timestamp())],
                int(),
                $name as ScalarKernel,
            )],
            |t| {
                derived_from(match t {
                    [a] if is_time(a) => {
                        Some(Signature::new(&[("time", (*a).clone())], int(), $name))
                    }
                    _ => None,
                })
            },
            $summary,
            $example,
        )
    };
}

/// `name(time, count)`, the time moved by a count of units.
macro_rules! shift {
    ($name:ident, $takes:ident, $summary:literal, $example:literal) => {
        declare(
            stringify!($name),
            vec![Signature::new(
                &[("time", timestamp()), ("count", int())],
                timestamp(),
                $name as ScalarKernel,
            )],
            |t| {
                derived_from(match t {
                    [a, b] if $takes(a) && is_int(b) => Some(Signature::new(
                        &[("time", (*a).clone()), ("count", (*b).clone())],
                        (*a).clone(),
                        $name,
                    )),
                    _ => None,
                })
            },
            $summary,
            $example,
        )
    };
}

pub fn scalar_functions() -> Vec<Arc<ScalarFunction>> {
    let mut functions = vec![
        declare(
            "date",
            vec![Signature::new(
                &[("time", timestamp())],
                date_type(),
                date as ScalarKernel,
            )],
            |t| derived_from(match t {
                [a] if is_time(a) => {
                    Some(Signature::new(&[("time", (*a).clone())], date_type(), date))
                }
                _ => None,
            }),
            "The day a timestamp falls on.",
            "date(\"2026-03-05 14:30:00\"::timestamp)",
        ),
        part!(year, "The year.", "year(\"2026-03-05 14:30:00\"::timestamp)"),
        part!(quarter, "The quarter of the year, 1 to 4.", "quarter(\"2026-03-05 14:30:00\"::timestamp)"),
        part!(month, "The month, 1 to 12.", "month(\"2026-03-05 14:30:00\"::timestamp)"),
        part!(day, "The day of the month, from 1.", "day(\"2026-03-05 14:30:00\"::timestamp)"),
        part!(hour, "The hour, 0 to 23.", "hour(\"2026-03-05 14:30:00\"::timestamp)"),
        part!(minute, "The minute, 0 to 59.", "minute(\"2026-03-05 14:30:00\"::timestamp)"),
        part!(second, "The second, 0 to 59.", "second(\"2026-03-05 14:30:00\"::timestamp)"),
        part!(weekday, "The day of the week, 1 (Monday) to 7.", "weekday(\"2026-03-05 14:30:00\"::timestamp)"),
        part!(epoch, "Seconds since 1970-01-01T00:00:00Z.", "epoch(\"2026-03-05 14:30:00\"::timestamp)"),
        declare(
            "truncate",
            vec![Signature::new(
                &[("time", timestamp()), ("unit", text())],
                timestamp(),
                truncate as ScalarKernel,
            )],
            |t| derived_from(match t {
                [a, b] if is_time(a) && is_text(b) => Some(Signature::new(
                    &[("time", (*a).clone()), ("unit", (*b).clone())],
                    (*a).clone(),
                    truncate,
                )),
                _ => None,
            }),
            "The start of the year, quarter, month, week, day, hour, minute or second the time is in.",
            r#"truncate("2026-03-05 14:30:00"::timestamp, "month")"#,
        ),
        shift!(
            add_days,
            is_time,
            "The time a number of days later.",
            "add_days(\"2026-03-05 14:30:00\"::timestamp, 7)"
        ),
        shift!(
            add_seconds,
            is_timestamp,
            "The timestamp a number of seconds later.",
            "add_seconds(\"2026-03-05 14:30:00\"::timestamp, 3600)"
        ),
        declare(
            "seconds_between",
            vec![Signature::new(
                &[("from", timestamp()), ("to", timestamp())],
                int(),
                seconds_between as ScalarKernel,
            )],
            |t| derived_from(match t {
                [a, b] if is_time(a) && is_time(b) => Some(Signature::new(
                    &[("from", (*a).clone()), ("to", (*b).clone())],
                    int(),
                    seconds_between,
                )),
                _ => None,
            }),
            "Whole seconds from the first time to the second.",
            "seconds_between(\"2026-03-05 14:30:00\"::timestamp, \"2026-03-06 09:00:00\"::timestamp)",
        ),
    ];
    for function in &mut functions {
        match function.name.as_str() {
            "truncate" => function.check_literals = Some(check_unit),
            // Two times: `seconds_between(day, "2026-01-01")`.
            "seconds_between" => function.alike = true,
            _ => {}
        }
    }
    functions.into_iter().map(Arc::new).collect()
}
