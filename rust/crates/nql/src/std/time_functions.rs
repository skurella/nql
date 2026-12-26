//! Functions of dates and timestamps. A zoned timestamp is read in UTC.
//!
//! A timestamp's value is a `Value::Timestamp`, or, in a JSON catalog, its
//! ISO text; a function that gives a time back keeps the form it was given.

use std::sync::Arc;

use crate::error::{ErrorKind, NqlError};
use crate::plan::functions::{
    derived_from, Argument, Call, DeriveSignature, Doc, Function, Monotone, Parameter,
    ScalarFunction, ScalarKernel, Signature,
};
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::plan::ops::Operation;
use crate::syntax::span::Span;
use crate::types::cardinality::{Alignment, Cardinality, Minted};
use crate::types::domain::Domain;
use crate::types::element::PrimitiveType;
use crate::types::time::{Length, Period, Timestamp};
use crate::types::ty::{cardinality_of, element_kind, element_of, list_depth, wrap, NqlType};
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

fn text_of(value: &Value) -> &str {
    match value {
        Value::Text(text) => text,
        other => panic!("{other:?} is not a text"),
    }
}

/// The length a text names, as `5 minutes`.
fn length_of(value: &Value) -> Result<Length, String> {
    let text = text_of(value);
    let period = Period::parse(text)?;
    period
        .length()
        .ok_or_else(|| format!("{text:?} is too long"))
}

/// The length of a window a text names.
pub(crate) fn window_of(value: &Value) -> Result<Length, String> {
    let length = length_of(value)?;
    match length {
        Length::Seconds(n) | Length::Months(n) if n > 0 => Ok(length),
        _ => Err(format!(
            "{:?} is no length of time: the number must be at least 1",
            text_of(value)
        )),
    }
}

/// The length a time is moved by: a month has no one length, so that moving by
/// months would not keep times in their order.
pub(crate) fn duration_of(value: &Value) -> Result<i64, String> {
    match length_of(value)? {
        Length::Seconds(seconds) => Ok(seconds),
        Length::Months(_) => Err(format!(
            "{:?} has no fixed length: one of seconds, minutes, hours, days or weeks",
            text_of(value)
        )),
    }
}

fn check_unit(literals: &[Option<&Value>]) -> Result<(), String> {
    match literals.get(1) {
        Some(Some(unit @ Value::Text(_))) => window_of(unit).map(|_| ()),
        _ => Ok(()),
    }
}

fn check_duration(literals: &[Option<&Value>]) -> Result<(), String> {
    match literals.get(1) {
        Some(Some(duration @ Value::Text(_))) => duration_of(duration).map(|_| ()),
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
    in_form_of(a[0], instant(a[0])?.floor(window_of(a[1])?))
}

fn add(a: &[&Value]) -> Result<Value, String> {
    in_form_of(a[0], shifted(instant(a[0])?, duration_of(a[1])?, 1)?)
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

/// The most windows `windows` gives of one time.
const MOST_WINDOWS: usize = 10_000;

/// The starts, ascending, of the windows of length `size` that start at
/// multiples of `every` and hold `time`, in the form of `time`.
pub fn windows(time: &Value, size: &Value, every: &Value) -> Value {
    window_starts(time, size, every).unwrap_or_else(|message| Value::Error(message.into()))
}

fn window_starts(time: &Value, size: &Value, every: &Value) -> Result<Value, String> {
    let at = instant(time)?;
    let (size, every) = (window_of(size)?, window_of(every)?);
    check_steps(size, every)?;
    if let (Value::Date(_), Length::Seconds(step)) = (time, every) {
        if step % 86_400 != 0 {
            return Err("the windows of a date start on whole days".to_string());
        }
    }
    let back = match every {
        Length::Seconds(n) => Length::Seconds(-n),
        Length::Months(n) => Length::Months(-n),
    };

    // From the last window that starts at or before the time, back to the
    // first that still holds it.
    let mut starts = Vec::new();
    let mut start = at.floor(every);
    while start.checked_add(size).ok_or(RANGE)? > at {
        if starts.len() == MOST_WINDOWS {
            return Err(format!("more than {MOST_WINDOWS} windows hold a time"));
        }
        starts.push(in_form_of(time, start)?);
        start = start.checked_add(back).ok_or(RANGE)?;
    }
    starts.reverse();
    Ok(Value::List(starts))
}

/// A window of months starts on the first of a month, so that each ends before
/// the next one does.
fn check_steps(size: Length, every: Length) -> Result<(), String> {
    match (size, every) {
        (Length::Months(_), Length::Seconds(_)) => {
            Err("windows of months start every so many months".to_string())
        }
        _ => Ok(()),
    }
}

/// `windows(time, size, every)`.
pub struct WindowsFunction {
    parameters: Vec<Parameter>,
}

impl WindowsFunction {
    #[allow(clippy::new_without_default)]
    pub fn new() -> WindowsFunction {
        WindowsFunction {
            parameters: ["time", "size", "every"]
                .map(|name| Parameter::positional(name, None))
                .to_vec(),
        }
    }
}

impl Function for WindowsFunction {
    fn name(&self) -> &str {
        "windows"
    }

    fn signatures_parameters(&self) -> Vec<&[Parameter]> {
        vec![&self.parameters]
    }

    fn doc(&self) -> Option<Doc> {
        Some(Doc {
            summary: "The starts of the windows of length `size`, starting every `every`, that \
                      hold the time.",
            example: r#"windows("2026-03-05 14:33:00"::timestamp, "1 hour", "15 minutes")"#,
        })
    }

    fn build(self: Arc<Self>, call: &mut dyn Call) -> Result<NodeId, NqlError> {
        let arguments: [Argument; 3] = [
            call.argument("time")?,
            call.argument("size")?,
            call.argument("every")?,
        ];
        let refused = |message: &str, span: Span| {
            NqlError::new(ErrorKind::Annotation, message.to_string(), span)
        };
        let of = |call: &dyn Call, argument: &Argument, taken: fn(&PrimitiveType) -> bool| {
            let element = element_kind(call.plan().ty(argument.node)).as_primitive();
            element.is_some_and(taken)
        };
        let [time, size, every] = &arguments;
        if !(of(call, time, is_time) && of(call, size, is_text) && of(call, every, is_text)) {
            return Err(refused(
                "function 'windows' takes a time and two lengths of time",
                call.span(),
            ));
        }

        // Lengths written in the query are checked now.
        let [size_given, every_given] = [size, every].map(|a| constant_text(call.plan(), a.node));
        let mut lengths = Vec::new();
        for (given, argument) in [(size_given, size), (every_given, every)] {
            if let Some(value) = given {
                let length = window_of(&value).map_err(|message| {
                    refused(&format!("function 'windows': {message}"), argument.span)
                })?;
                lengths.push(length);
            }
        }
        if let [size_length, every_length] = lengths[..] {
            check_steps(size_length, every_length).map_err(|message| {
                refused(&format!("function 'windows': {message}"), every.span)
            })?;
        }

        // At most one argument is a list in each row of `K`; the others are
        // paired with its rows.
        let context = call.context();
        let lists: Vec<NodeId> = arguments
            .iter()
            .map(|a| a.node)
            .filter(|node| list_depth(call.plan().ty(*node)) > context.len())
            .collect();
        let (nodes, cardinality): (Vec<NodeId>, Cardinality) = match lists.as_slice() {
            [] => (arguments.iter().map(|a| a.node).collect(), context),
            [donor] => {
                let donor = *donor;
                let nodes = arguments
                    .iter()
                    .map(|a| call.lift(a.node, donor, a.span))
                    .collect();
                (nodes, cardinality_of(call.plan().ty(donor)))
            }
            _ => {
                return Err(refused(
                    "function 'windows' cannot be applied between two lists",
                    call.span(),
                ))
            }
        };

        let optional = nodes
            .iter()
            .any(|node| element_of(call.plan().ty(*node)).optional);
        let element = element_kind(call.plan().ty(nodes[0])).clone();
        let starts = NqlType::list(
            Alignment::minted(Minted::Rows),
            NqlType {
                kind: element,
                optional: false,
            },
            optional,
        );
        let depth = cardinality.len();
        Ok(call.add(
            NodeKind::Apply {
                operation: Operation::Windows,
                arguments: nodes,
                depth,
            },
            wrap(starts, &cardinality),
        ))
    }
}

/// The text a node holds where the query writes it, lifted or not.
fn constant_text(plan: &Plan, mut node: NodeId) -> Option<Value> {
    while let NodeKind::Lift { producer, .. } = plan.kind(node) {
        node = *producer;
    }
    match plan.kind(node) {
        NodeKind::Literal {
            value: value @ Value::Text(_),
        } => Some(value.clone()),
        _ => None,
    }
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

/// The arguments each of these never decreases in: a later time gives no
/// earlier window, date or year. Not the hour, weekday, month or day, which
/// come round again.
fn monotone(name: &str) -> Option<Monotone> {
    let (parameters, arguments): (usize, &[usize]) = match name {
        "date" | "year" | "epoch" => (1, &[0]),
        "truncate" | "add" => (2, &[0]),
        "add_days" | "add_seconds" => (2, &[0, 1]),
        _ => return None,
    };
    Some(Monotone {
        parameters,
        arguments,
    })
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
            "The start of the year, quarter, month, week, day, hour, minute or second, or of a \
             number of them, such as \"5 minutes\", that the time is in; counted from 1970-01-01, \
             weeks from a Monday.",
            r#"truncate("2026-03-05 14:33:00"::timestamp, "5 minutes")"#,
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
            "add",
            vec![Signature::new(
                &[("time", timestamp()), ("duration", text())],
                timestamp(),
                add as ScalarKernel,
            )],
            |t| derived_from(match t {
                [a, b] if is_timestamp(a) && is_text(b) => Some(Signature::new(
                    &[("time", (*a).clone()), ("duration", (*b).clone())],
                    (*a).clone(),
                    add,
                )),
                _ => None,
            }),
            "The timestamp a duration later, such as \"30 minutes\" or \"-1 day\".",
            r#"add("2026-03-05 14:30:00"::timestamp, "30 minutes")"#,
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
            "add" => function.check_literals = Some(check_duration),
            // Two times: `seconds_between(day, "2026-01-01")`.
            "seconds_between" => function.alike = true,
            _ => {}
        }
        function.monotone = monotone(&function.name);
    }
    functions.into_iter().map(Arc::new).collect()
}
