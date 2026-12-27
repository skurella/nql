//! `sessions`: a list's elements in the runs that a pause of more than the gap
//! separates.

use std::sync::Arc;

use super::time_functions::duration_of;
use crate::error::{singleton_message, ErrorKind, NqlError};
use crate::plan::functions::{
    Call, Default as ArgumentDefault, Doc, Function, Parameter, PassedBy,
};
use crate::plan::node::{NodeId, NodeKind};
use crate::plan::ops::Operation;
use crate::types::cardinality::{Alignment, Axis, Minted};
use crate::types::domain::Domain;
use crate::types::element::FieldDef;
use crate::types::time::Timestamp;
use crate::types::ty::{element_of, list_depth, strip, wrap, NqlType};
use crate::types::value::Value;

/// `sessions(xs, at: time, gap: "30 minutes")`.
pub struct SessionsFunction {
    parameters: Vec<Parameter>,
}

impl SessionsFunction {
    #[allow(clippy::new_without_default)]
    pub fn new() -> SessionsFunction {
        let named = |name, example| Parameter {
            name,
            ty: None,
            passed_by: PassedBy::Name,
            default: Some(ArgumentDefault::Required),
            example: Some(example),
        };
        SessionsFunction {
            parameters: vec![
                Parameter::positional("input", None),
                named("at", "ts"),
                named("gap", "\"30 minutes\""),
            ],
        }
    }
}

impl Function for SessionsFunction {
    fn name(&self) -> &str {
        "sessions"
    }

    fn signatures_parameters(&self) -> Vec<&[Parameter]> {
        vec![&self.parameters]
    }

    fn doc(&self) -> Option<Doc> {
        Some(Doc {
            summary: "The elements in order of `at:`, split where more than `gap:` passes \
                      between two: each session's `start`, `end` and elements as `value`.",
            example: "sessions([{t: \"2026-01-01\"::timestamp}], at: t, gap: \"30 minutes\")",
        })
    }

    /// Once per row of the context. `at:` is evaluated per element, as
    /// `sort`'s `by:`; the gap is a literal.
    fn build(self: Arc<Self>, call: &mut dyn Call) -> Result<NodeId, NqlError> {
        let fail = |message: String, call: &dyn Call| {
            NqlError::new(ErrorKind::Annotation, message, call.span())
        };
        let input = call.argument("input")?.node;
        let input_type = call.plan().ty(input).clone();
        let context = call.context();
        let depth = context.len();
        if list_depth(&input_type) != depth + 1 {
            return Err(fail(
                singleton_message("sessions", &context, call.sibling_named("input")),
                call,
            ));
        }

        for name in ["at", "gap"] {
            if call.uses_default_argument(name) {
                return Err(fail(format!("sessions needs '{name}:'"), call));
            }
        }

        let gap = call.argument("gap")?.node;
        let mut literal = gap;
        while let NodeKind::Lift { producer, .. } = call.plan().kind(literal) {
            literal = *producer;
        }
        let gap = match call.plan().kind(literal) {
            NodeKind::Literal { value } => duration_of(value).map_err(|e| fail(e, call))?,
            _ => return Err(fail("'gap' is a length of time written here".into(), call)),
        };
        if gap < 0 {
            return Err(fail(
                "'gap' is a length of time that is not negative".into(),
                call,
            ));
        }

        let at = call.apply_expression("at", input)?;
        let time = strip(call.plan().ty(at), depth + 1).clone();
        let is_time = time
            .kind
            .as_primitive()
            .is_some_and(|p| matches!(p.domain(), Domain::Date | Domain::Timestamp { .. }));
        if !is_time || time.optional {
            return Err(fail(
                "'at' is a date or a timestamp that is never null".into(),
                call,
            ));
        }

        let value = NqlType::list(
            Alignment::minted(Minted::Value),
            element_of(&input_type).clone(),
            false,
        );
        let session = NqlType::structure(
            vec![
                FieldDef::new("start", time.clone()),
                FieldDef::new("end", time),
                FieldDef::new("value", value),
            ],
            false,
        );
        let mut cardinality = context;
        let optional = crate::types::ty::is_optional_at(&input_type, depth);
        cardinality.push(Axis::new(Alignment::minted(Minted::Rows), optional));
        Ok(call.add(
            NodeKind::Apply {
                operation: Operation::Sessions { gap },
                arguments: vec![input, at],
                depth,
            },
            wrap(session, &cardinality),
        ))
    }
}

/// When `value` is, or the error that stands for it.
pub(crate) fn time_of(value: &Value) -> Result<Timestamp, Value> {
    match value {
        Value::Timestamp(t) => Ok(*t),
        Value::Date(days) => Ok(Timestamp::from_date(*days)),
        Value::Error(message) => Err(Value::Error(message.clone())),
        other => Err(Value::Error(
            format!("sessions: {other:?} is no time").into(),
        )),
    }
}

/// Whether a session whose last element is at `last` ends before `next`: more
/// than `gap` seconds pass between them.
pub(crate) fn ends(last: Timestamp, next: Timestamp, gap: i64) -> bool {
    let limit = last.checked_add_seconds(gap);
    limit.is_some_and(|limit| next > limit)
}

/// The sessions of `elements`, whose times are `times`, in the order of time.
pub fn sessions(elements: &[Value], times: &[Value], gap: i64) -> Value {
    let mut ordered = Vec::with_capacity(times.len());
    for (at, time) in times.iter().enumerate() {
        match time_of(time) {
            Ok(time) => ordered.push((time, at)),
            Err(error) => return error,
        }
    }
    ordered.sort();

    let mut found = Vec::new();
    for run in ordered.chunk_by(|(last, _), (next, _)| !ends(*last, *next, gap)) {
        let (first, last) = (run[0], run[run.len() - 1]);
        let rows = run.iter().map(|&(_, at)| elements[at].clone()).collect();
        found.push(Value::Struct(vec![
            times[first.1].clone(),
            times[last.1].clone(),
            Value::List(rows),
        ]));
    }
    Value::List(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(secs: i64) -> Value {
        Value::Timestamp(Timestamp { secs, nanos: 0 })
    }

    #[test]
    fn a_pause_longer_than_the_gap_starts_a_session() {
        let elements: Vec<Value> = (0..4).map(Value::Int).collect();
        let times = [at(100), at(0), at(111), at(10)];
        let session = |start, end, rows: &[i64]| {
            let rows = rows.iter().map(|&n| Value::Int(n)).collect();
            Value::Struct(vec![at(start), at(end), Value::List(rows)])
        };
        let found = sessions(&elements, &times, 10);
        let wanted = vec![
            session(0, 10, &[1, 3]),
            session(100, 100, &[0]),
            session(111, 111, &[2]),
        ];
        assert_eq!(found, Value::List(wanted));
        assert_eq!(sessions(&[], &[], 10), Value::List(Vec::new()));
    }
}
