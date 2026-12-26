//! The type a cast's target gives, learned by executing the target's plan
//! while the plan is being built (`planner/lqp/target.py`).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::error::{ErrorKind, NqlError};
use crate::exec::Executor;
use crate::plan::catalog::SchemaCatalog;
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::plan::scope::{Context, Frame, Scope};
use crate::plan::slots::slots;
use crate::syntax::span::Span;
use crate::types::cardinality::same_cardinality;
use crate::types::ty::{cardinality_of, element_kind, element_of};
use crate::types::value::{TypeValue, Value};

fn annotation_error(message: impl Into<String>, span: Span) -> NqlError {
    NqlError::new(ErrorKind::Annotation, message, span)
}

/// The inputs of the contexts that add an axis to `K`: the nodes that supply
/// `K`'s rows. A context counts once for all its records, and its input
/// frames' inputs count too (`group`'s `into:` reads its rows through them).
fn inputs_of_context(scope: &Scope) -> HashSet<NodeId> {
    let mut inputs = HashSet::new();
    let mut previous = Context::root();
    let mut adds_axis = false;
    let records: Vec<(&Context, &Frame)> = scope.records().collect();
    for (context, frame) in records.into_iter().rev() {
        if !context.same(&previous) {
            adds_axis = context.depth > previous.depth;
            previous = context.clone();
        }
        if !adds_axis {
            continue;
        }
        inputs.extend(context.input);
        if let Frame::Input(input_frame) = frame {
            inputs.insert(input_frame.input);
        }
    }
    inputs
}

/// The donors of the lifts in `target`, each with its greatest depth, and the
/// nodes `target` reads as values. An error when it reaches one of `inputs` or
/// data, other than as a lift's donor.
fn reach(
    plan: &Plan,
    target: NodeId,
    inputs: &HashSet<NodeId>,
    span: Span,
) -> Result<(HashMap<NodeId, usize>, HashSet<NodeId>), NqlError> {
    let mut donor_depths: HashMap<NodeId, usize> = HashMap::new();
    let mut reached: HashSet<NodeId> = HashSet::new();
    // Depth first, children in slot order.
    let mut stack = vec![target];
    while let Some(node) = stack.pop() {
        if inputs.contains(&node) {
            return Err(annotation_error(
                "the cast's target depends on its row",
                span,
            ));
        }
        if !reached.insert(node) {
            continue;
        }
        match plan.kind(node) {
            NodeKind::Scan { .. } | NodeKind::Link { .. } | NodeKind::Lookup(_) => {
                return Err(annotation_error("the cast's target reads data", span));
            }
            // A lift reads only its donor's lengths: record the donor, don't
            // follow it.
            NodeKind::Lift {
                producer,
                donor,
                depth,
                ..
            } => {
                let greatest = donor_depths.entry(*donor).or_insert(0);
                *greatest = (*greatest).max(*depth);
                stack.push(*producer);
            }
            kind => stack.extend(slots(kind).into_iter().rev().map(|slot| slot.child)),
        }
    }
    Ok((donor_depths, reached))
}

/// The type value that a cast's `target`, built in `scope`, gives.
///
/// The target is an ordinary expression, evaluated once per row of the
/// enclosing context `K` of `scope`. It must be one type, the same in every
/// row, so it may read no data: it is executed here, with `K` standing in as
/// one row that it cannot read. `span` is the target's, for the errors.
pub fn type_of_target(
    plan: &Plan,
    target: NodeId,
    scope: &Scope,
    catalog: &SchemaCatalog,
    span: Span,
) -> Result<Arc<TypeValue>, NqlError> {
    let context_cardinality = scope.context().cardinality();

    // The target is one non-optional type per row of `K`.
    let target_type = plan.ty(target);
    let is_type = element_kind(target_type)
        .as_primitive()
        .is_some_and(|p| p.is_type());
    let one_per_row = same_cardinality(&cardinality_of(target_type), context_cardinality);
    if !one_per_row {
        return Err(annotation_error("the cast's target is not a type", span));
    }
    if !is_type {
        return Err(annotation_error("the cast's target is not a type", span));
    }
    if element_of(target_type).optional {
        return Err(annotation_error("the cast's target is not a type", span));
    }

    // The target may reach `K`'s inputs and data only as a lift's donor.
    let inputs = inputs_of_context(scope);
    let (donor_depths, reached) = reach(plan, target, &inputs, span)?;

    // A donor not also reached as a value is stood in for by one-element
    // lists around an error.
    let mut known: HashMap<NodeId, Value> = HashMap::new();
    for (donor, depth) in donor_depths {
        if reached.contains(&donor) {
            continue;
        }
        let mut stand_in = Value::Error(Arc::from("the cast's target read a stand-in"));
        for _ in 0..depth {
            stand_in = Value::List(vec![stand_in]);
        }
        known.insert(donor, stand_in);
    }

    // Execute the target; an error value it holds is the annotation error.
    let mut value = Executor::new(catalog)
        .with_known(known)
        .execute(plan, target)
        .map_err(|error| annotation_error(error.0, span))?;

    // K stood in as one row: unwrap its levels.
    for _ in context_cardinality {
        value = match value {
            Value::List(mut items) if items.len() == 1 => items.remove(0),
            _ => {
                return Err(annotation_error(
                    "the cast's target depends on its row",
                    span,
                ))
            }
        };
    }
    match value {
        Value::Type(type_value) => Ok(type_value),
        other => panic!("{other:?} is not a type value"),
    }
}
