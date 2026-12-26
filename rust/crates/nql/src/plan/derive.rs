//! What follows from the domains of primitive types: which convert without
//! being asked, the one type several have, and constants, which take the type
//! of what they meet.

use std::collections::HashMap;
use std::sync::Arc;

use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::types::cardinality::{Alignment, Minted};
use crate::types::decimal::Decimal;
use crate::types::domain::{convert, holds, is_implicit, Domain};
use crate::types::element::{
    FieldDef, Kind, ListType, PrimitiveType, StructType, BOOL_NAME, TYPE_NAME,
};
use crate::types::ty::{element_kind, list_depth, NqlType};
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

/// The one type several types have, for `??`, list literals, `union` and
/// `recurse` as for operators: lists item by item and structs field by field,
/// with the same names in the same order, and primitives by
/// `common_primitive`. It is optional at each level where one of them is, and
/// every list has a fresh alignment minted as `origin`. None where there is
/// none. `types` is not empty.
pub fn unified(types: &[NqlType], origin: Minted) -> Option<NqlType> {
    let kind = match &types[0].kind {
        Kind::Primitive(first) => {
            let primitives: Vec<&PrimitiveType> = types
                .iter()
                .map(|t| t.kind.as_primitive())
                .collect::<Option<_>>()?;
            if primitives.iter().all(|p| *p == first) {
                Kind::Primitive(first.clone())
            } else {
                Kind::Primitive(common_primitive(&primitives)?)
            }
        }
        Kind::List(_) => {
            let items: Vec<NqlType> = types
                .iter()
                .map(|t| t.kind.as_list().map(|list| (*list.item).clone()))
                .collect::<Option<_>>()?;
            let item = unified(&items, origin)?;
            Kind::List(ListType::new(Alignment::minted(origin), item))
        }
        Kind::Struct(first) => {
            let structs: Vec<&StructType> = types
                .iter()
                .map(|t| t.kind.as_struct())
                .collect::<Option<_>>()?;
            let names = |s: &StructType| -> Vec<String> {
                s.fields.iter().map(|f| f.name.clone()).collect()
            };
            if structs.iter().any(|other| names(other) != names(first)) {
                return None;
            }
            let fields = (0..first.fields.len())
                .map(|index| {
                    let of_each: Vec<NqlType> =
                        structs.iter().map(|s| s.fields[index].ty.clone()).collect();
                    let ty = unified(&of_each, origin)?;
                    Some(FieldDef::new(&first.fields[index].name, ty))
                })
                .collect::<Option<Vec<_>>>()?;
            // A record's name and links stay where every side has the same.
            let mut common = StructType::new(fields);
            if structs.iter().all(|other| first.shares_links(other)) {
                common.name = first.name.clone();
                common.links = first.links.clone();
            }
            Kind::Struct(common)
        }
    };
    Some(NqlType {
        kind,
        optional: types.iter().any(|t| t.optional),
    })
}

/// `ty` with what is under all its list levels of the kind `element` is, each
/// level as optional as it was.
pub fn with_element(ty: &NqlType, element: &NqlType) -> NqlType {
    let kind = match &ty.kind {
        Kind::List(list) => Kind::List(ListType::new(
            list.alignment.clone(),
            with_element(&list.item, element),
        )),
        _ => element.kind.clone(),
    };
    NqlType {
        kind,
        optional: ty.optional,
    }
}

// --- Constants ---------------------------------------------------------------

/// The value of an expression that reads nothing: a literal, `-` of a
/// constant, or `+ - *` of constants. Numbers are computed exactly, a float
/// literal taken as written.
#[derive(Clone, Debug, PartialEq)]
pub enum Constant {
    /// `point`: one of the literals it is made of is written with a point.
    Number {
        value: Decimal,
        point: bool,
    },
    Text(Arc<str>),
    Bool(bool),
}

/// The constant `node` is, seen through its lift and implicit casts, if it is
/// one of the reference's types.
pub fn constant_of(plan: &Plan, node: NodeId) -> Option<Constant> {
    constant(plan, node, &mut HashMap::new())
}

/// `constant_of`, each node looked at once: names may share subexpressions.
fn constant(
    plan: &Plan,
    node: NodeId,
    seen: &mut HashMap<NodeId, Option<Constant>>,
) -> Option<Constant> {
    if let Some(known) = seen.get(&node) {
        return known.clone();
    }
    let found = look(plan, node, seen);
    seen.insert(node, found.clone());
    found
}

fn look(
    plan: &Plan,
    node: NodeId,
    seen: &mut HashMap<NodeId, Option<Constant>>,
) -> Option<Constant> {
    let primitive = element_kind(plan.ty(node)).as_primitive()?;
    if !is_reference(primitive) {
        return None;
    }
    let number = |value, point| Constant::Number { value, point };
    match plan.kind(node) {
        NodeKind::Literal { value } => match value {
            Value::Int(n) => Some(number(Decimal::from(*n), false)),
            Value::Float(x) => {
                let written = plan.written.get(&node).copied();
                written
                    .or_else(|| Decimal::from_f64(*x))
                    .map(|value| number(value, true))
            }
            Value::Text(text) => Some(Constant::Text(text.clone())),
            Value::Bool(b) => Some(Constant::Bool(*b)),
            _ => None,
        },
        NodeKind::Lift { producer, .. } => constant(plan, *producer, seen),
        NodeKind::Cast {
            operand,
            conversion: Some(conversion),
            ..
        } if conversion.implicit => constant(plan, *operand, seen),
        NodeKind::Function {
            signature,
            arguments,
        } => {
            let mut point = false;
            let mut numbers = Vec::with_capacity(arguments.len());
            for argument in arguments {
                match constant(plan, *argument, seen)? {
                    Constant::Number {
                        value,
                        point: written,
                    } => {
                        numbers.push(value);
                        point |= written;
                    }
                    Constant::Text(_) | Constant::Bool(_) => return None,
                }
            }
            let result = match (signature.function.name.as_str(), numbers.as_slice()) {
                ("-", [a]) => a.checked_neg(),
                ("+", [a, b]) => a.checked_add(b),
                ("-", [a, b]) => a.checked_sub(b),
                ("*", [a, b]) => a.checked_mul(b),
                _ => None,
            };
            result.map(|value| number(value, point))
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
/// does. Where the constant is `compared` with it, rather than computed with,
/// a literal with a point beside a 32-bit float rounds to the nearest one. A text must be the text form of a date, timestamp, one-of or opaque
/// type that it meets: the error says that it is not.
pub fn retyped(
    constant: &Constant,
    other: &PrimitiveType,
    compared: bool,
) -> Result<Option<(PrimitiveType, Value)>, String> {
    for target in [other, other.widest()] {
        let domain = target.domain();
        if *domain == Domain::Dynamic {
            continue;
        }
        let value = match constant {
            // A literal written with a point is never an integer.
            Constant::Number { point: true, .. } if matches!(domain, Domain::Integer { .. }) => {
                None
            }
            Constant::Number { value, point: true }
                if compared && *domain == (Domain::Float { bits: 32 }) =>
            {
                Some(Value::Float(f64::from(value.to_f64() as f32)))
            }
            Constant::Number { value, .. } => {
                let number = Value::Decimal(*value);
                holds(domain, &number)
                    .then(|| convert(&number, &Domain::decimal(), domain, target.qualified_name()))
                    .and_then(Result::ok)
            }
            Constant::Bool(b) => (*domain == Domain::Bool).then_some(Value::Bool(*b)),
            Constant::Text(text) => {
                let written = Value::Text(text.clone());
                let read = target.read(&written, &Domain::text());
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
