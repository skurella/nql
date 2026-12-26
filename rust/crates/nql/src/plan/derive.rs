//! What follows from the domains of primitive types: which convert without
//! being asked, the one type several have, and constants, which take the type
//! of what they meet.

use std::sync::Arc;

use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::types::decimal::Decimal;
use crate::types::domain::{convert, holds, is_implicit, Domain};
use crate::types::element::{PrimitiveType, BOOL_NAME, TYPE_NAME};
use crate::types::ty::{element_kind, list_depth};
use crate::types::value::{format_literal, Value};

/// Whether `ty` is one of the reference's types, or `type`: those that the
/// declared signatures are written for.
pub fn is_reference(ty: &PrimitiveType) -> bool {
    matches!(
        ty.qualified_name(),
        "int" | "float" | "text" | "timestamp" | BOOL_NAME | TYPE_NAME
    )
}

/// Whether `from` converts to `to` without being asked: as their domains say,
/// and every integer to every float. Nothing converts to `dynamic` so.
pub fn implicitly(from: &PrimitiveType, to: &PrimitiveType) -> bool {
    if from == to {
        return true;
    }
    match (from.domain(), to.domain()) {
        (_, Domain::Dynamic) => false,
        (Domain::Integer { .. }, Domain::Float { .. }) => true,
        (from, to) => is_implicit(from, to),
    }
}

/// The one type of several, or None. The candidates are the types and those
/// they widen to, of which only those that all of `types` convert to
/// implicitly are kept. Of these:
///
/// 1. the narrowest: one that converts implicitly to every other candidate
///    (else the first candidate);
/// 2. among the candidates of its domain, a standard type;
/// 3. then the first by qualified name.
///
/// So the order of `types` does not matter between types of one domain.
pub fn common_primitive(types: &[&PrimitiveType]) -> Option<PrimitiveType> {
    let holds_all = |to: &PrimitiveType| types.iter().all(|from| implicitly(from, to));
    let candidates: Vec<&PrimitiveType> = types
        .iter()
        .copied()
        .chain(types.iter().map(|t| t.widest()))
        .filter(|c| holds_all(c))
        .collect();
    let narrowest = candidates
        .iter()
        .find(|c| candidates.iter().all(|other| implicitly(c, other)))
        .or(candidates.first())?;
    candidates
        .iter()
        .filter(|c| c.domain() == narrowest.domain())
        .min_by_key(|c| (c.package().is_some(), c.qualified_name()))
        .map(|c| (*c).clone())
}

// --- Constants ---------------------------------------------------------------

/// The value of an expression that reads nothing: a literal, `-` of a
/// constant, or `+ - *` of constants. Numbers are computed exactly, a float
/// literal taken as its shortest decimal.
#[derive(Clone, Debug, PartialEq)]
pub enum Constant {
    Number(Decimal),
    Text(Arc<str>),
    Bool(bool),
}

/// The constant `node` is, seen through its lift and implicit casts, if it is
/// one of the reference's types.
pub fn constant_of(plan: &Plan, node: NodeId) -> Option<Constant> {
    let primitive = element_kind(plan.ty(node)).as_primitive()?;
    if !is_reference(primitive) {
        return None;
    }
    match plan.kind(node) {
        NodeKind::Literal { value } => match value {
            Value::Int(n) => Some(Constant::Number(Decimal::from(*n))),
            Value::Float(x) => Decimal::from_f64(*x).map(Constant::Number),
            Value::Text(text) => Some(Constant::Text(text.clone())),
            Value::Bool(b) => Some(Constant::Bool(*b)),
            _ => None,
        },
        NodeKind::Lift { producer, .. } => constant_of(plan, *producer),
        NodeKind::Cast {
            operand,
            conversion: Some(conversion),
            ..
        } if conversion.implicit => constant_of(plan, *operand),
        NodeKind::Function {
            signature,
            arguments,
        } => {
            let numbers: Option<Vec<Decimal>> = arguments
                .iter()
                .map(|argument| match constant_of(plan, *argument)? {
                    Constant::Number(n) => Some(n),
                    Constant::Text(_) | Constant::Bool(_) => None,
                })
                .collect();
            let result = match (signature.function.name.as_str(), numbers?.as_slice()) {
                ("-", [a]) => a.checked_neg(),
                ("+", [a, b]) => a.checked_add(b),
                ("-", [a, b]) => a.checked_sub(b),
                ("*", [a, b]) => a.checked_mul(b),
                _ => None,
            };
            result.map(Constant::Number)
        }
        _ => None,
    }
}

/// The donor and depth of the lift that gives the constant `node` its rows,
/// or None at top level.
pub fn constant_rows(plan: &Plan, node: NodeId) -> Option<(NodeId, usize)> {
    if list_depth(plan.ty(node)) == 0 {
        return None;
    }
    match plan.kind(node) {
        NodeKind::Lift { donor, depth, .. } => Some((*donor, *depth)),
        NodeKind::Cast { operand, .. } => constant_rows(plan, *operand),
        NodeKind::Function { arguments, .. } => constant_rows(plan, arguments[0]),
        other => panic!("a constant with rows is {other:?}"),
    }
}

/// `constant` as a value of the type of what it meets, `other`, or of the type
/// `other` widens to: the first that holds it exactly. None where neither
/// does. A text must be the text form of a date, timestamp, one-of or opaque
/// type that it meets: the error says that it is not.
pub fn retyped(
    constant: &Constant,
    other: &PrimitiveType,
) -> Result<Option<(PrimitiveType, Value)>, String> {
    for target in [other, other.widest()] {
        let domain = target.domain();
        if *domain == Domain::Dynamic {
            continue;
        }
        let value = match constant {
            Constant::Number(n) => {
                let number = Value::Decimal(*n);
                holds(domain, &number)
                    .then(|| convert(&number, &Domain::decimal(), domain, target.qualified_name()))
                    .and_then(Result::ok)
            }
            Constant::Bool(b) => (*domain == Domain::Bool).then_some(Value::Bool(*b)),
            Constant::Text(text) => {
                let written = Value::Text(text.clone());
                let read = convert(&written, &Domain::text(), domain, target.qualified_name());
                match domain {
                    Domain::Date
                    | Domain::Timestamp { .. }
                    | Domain::OneOf(_)
                    | Domain::Opaque(_) => Some(read.map_err(|_| {
                        format!(
                            "{} is not a value of {}",
                            format_literal(&written),
                            target.qualified_name()
                        )
                    })?),
                    Domain::Text { .. } => read.ok(),
                    _ => None,
                }
            }
        };
        if let Some(value) = value {
            return Ok(Some((target.clone(), value)));
        }
    }
    Ok(None)
}
