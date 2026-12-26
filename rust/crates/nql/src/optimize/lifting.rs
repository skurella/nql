//! Computing once what does not depend on the row.
//!
//! A node whose inputs are all lifts over the same axes of one context, of
//! values that are the same in every row there, is computed once, on what
//! those lifts repeat, and its value lifted: `f(lift(x), lift(y))` is
//! `lift(f(x, y))`. So `o.{share: total / sum(o.total)}` sums once, and a
//! value of an outer row is computed once per outer row. Every node that can
//! be is moved this way, so that one lift is left above the last of them; the
//! lifts in between are no longer read.
//!
//! An error value may so be computed for a context with no rows, where nothing
//! reads it.

use super::matching::{is_constant, rewrite, Rewrite, Rewritten};
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::plan::ops::Operation;
use crate::plan::slots::{map_children, slots};
use crate::types::ty::{cardinality_of, element_of, list_depth, same_type, wrap, NqlType};

/// Rewrites the plan below `root` so that no node repeats work over rows that
/// its inputs do not depend on.
pub fn lifted_out(plan: &Plan, root: NodeId) -> Rewritten {
    rewrite(plan, root, |new, kind, output_type, id| {
        Some(settle(new, kind.clone(), output_type.clone(), id))
    })
}

/// The node of `kind` and `output_type`, as far out as it can be computed.
fn settle(new: &mut Rewrite, kind: NodeKind, output_type: NqlType, from: NodeId) -> NodeId {
    if let NodeKind::Lift {
        producer,
        donor,
        zip_depth,
        depth,
    } = kind
    {
        return lift(new, producer, donor, (zip_depth, depth), output_type, from);
    }
    match hoisted(new, &kind, &output_type, from) {
        Some(node) => node,
        None => new.add(kind, output_type, from),
    }
}

/// How many leading axes a node of `kind` computes row by row.
fn row_depth(plan: &Plan, kind: &NodeKind, output_type: &NqlType) -> Option<usize> {
    let output = list_depth(output_type);
    Some(match kind {
        NodeKind::FieldAccess { producer, .. } => list_depth(plan.ty(*producer)),
        NodeKind::Function { .. }
        | NodeKind::Coalesce { .. }
        | NodeKind::HasValue { .. }
        | NodeKind::Struct { .. } => output,
        NodeKind::Cast { depth, .. }
        | NodeKind::Projection { depth, .. }
        | NodeKind::ListLiteral { depth, .. } => *depth,
        NodeKind::Filter { predicate, .. } => list_depth(plan.ty(*predicate)) - 1,
        NodeKind::GroupBy { .. } | NodeKind::Flatten { .. } => output - 1,
        NodeKind::Aggregate { operand, .. } => crate::plan::node::aggregate_context_depth(
            &cardinality_of(output_type),
            &cardinality_of(plan.ty(*operand)),
        ),
        // A direction changes no value: every axis is kept.
        NodeKind::Apply {
            operation: Operation::Direct { .. },
            ..
        } => output,
        NodeKind::Apply { depth, .. } => *depth,
        NodeKind::Match { zip_depth, .. } => *zip_depth,
        // Reads are not moved: a context with no rows reads nothing.
        NodeKind::Link { .. }
        | NodeKind::Scan { .. }
        | NodeKind::Target { .. }
        | NodeKind::Literal { .. }
        | NodeKind::Lift { .. }
        | NodeKind::Dynamic(_)
        | NodeKind::StructType { .. }
        | NodeKind::Placeholder
        | NodeKind::Recurse { .. } => return None,
    })
}

/// The node of `kind` computed once over some axes all its inputs are lifted
/// over, and lifted after; None where there are none.
fn hoisted(
    new: &mut Rewrite,
    kind: &NodeKind,
    output_type: &NqlType,
    from: NodeId,
) -> Option<NodeId> {
    // The axes `zip_depth..depth` that every input that varies repeats over.
    let mut depth = row_depth(&new.plan, kind, output_type)?;
    let mut zip_depth = 0;
    let mut donor = None;
    for slot in slots(kind) {
        if is_constant(&new.plan, slot.child) {
            continue;
        }
        let NodeKind::Lift {
            donor: of,
            zip_depth: zipped,
            depth: lifted,
            ..
        } = *new.plan.kind(slot.child)
        else {
            return None;
        };
        zip_depth = zip_depth.max(zipped);
        depth = depth.min(lifted);
        donor.get_or_insert(of);
    }
    let donor = donor?;
    if zip_depth >= depth {
        return None;
    }

    // The lifts are all to the rows of one context.
    let context = base(&new.plan, donor, depth);
    for slot in slots(kind) {
        if let NodeKind::Lift {
            donor: of,
            depth: lifted,
            ..
        } = *new.plan.kind(slot.child)
        {
            if lifted >= depth && base(&new.plan, of, depth) != context {
                return None;
            }
        }
    }

    // The node over its inputs without those axes, lifted over them.
    let mut inputs = Vec::new();
    for slot in slots(kind) {
        inputs.push((slot.child, without(new, slot.child, (zip_depth, depth))?));
    }
    let mut core = map_children(kind, &mut |child| {
        let found = inputs.iter().find(|(before, _)| *before == child);
        found.expect("every child is in a slot").1
    });
    shallower(&mut core, depth - zip_depth);
    let core_type = dropped(output_type, (zip_depth, depth));
    let core = settle(new, core, core_type, from);
    let lifted = lifted_type(&new.plan, core, donor, (zip_depth, depth));
    if !same_type(&lifted, output_type) {
        return None;
    }
    Some(lift(new, core, donor, (zip_depth, depth), lifted, from))
}

/// Takes `by` from the levels a node of `kind` records.
fn shallower(kind: &mut NodeKind, by: usize) {
    match kind {
        NodeKind::Apply {
            operation: Operation::Direct { .. },
            ..
        } => {}
        NodeKind::Cast { depth, .. }
        | NodeKind::Projection { depth, .. }
        | NodeKind::ListLiteral { depth, .. }
        | NodeKind::Apply { depth, .. } => *depth -= by,
        NodeKind::Match {
            zip_depth, depth, ..
        } => {
            *zip_depth -= by;
            *depth -= by;
        }
        _ => {}
    }
}

/// `ty` without its axes `zip_depth..depth`.
fn dropped(ty: &NqlType, (zip_depth, depth): (usize, usize)) -> NqlType {
    let mut cardinality = cardinality_of(ty);
    cardinality.drain(zip_depth..depth);
    wrap(element_of(ty).clone(), &cardinality)
}

/// The type of a lift of `producer` to `donor`.
fn lifted_type(
    plan: &Plan,
    producer: NodeId,
    donor: NodeId,
    (zip_depth, depth): (usize, usize),
) -> NqlType {
    let mut cardinality = cardinality_of(plan.ty(donor));
    cardinality.truncate(depth);
    cardinality.extend(cardinality_of(plan.ty(producer)).split_off(zip_depth));
    wrap(element_of(plan.ty(producer)).clone(), &cardinality)
}

/// The node whose first `depth` list levels `node` has, with the same nulls
/// and error values: a lift has its donor's, a field its struct's.
fn base(plan: &Plan, mut node: NodeId, depth: usize) -> NodeId {
    loop {
        node = match *plan.kind(node) {
            NodeKind::Lift {
                donor,
                depth: lifted,
                ..
            } if lifted >= depth => donor,
            NodeKind::FieldAccess { producer, .. } if list_depth(plan.ty(producer)) >= depth => {
                producer
            }
            _ => return node,
        };
    }
}

/// The value of `node` without the axes `zip_depth..depth`, which it repeats
/// over: what `node` lifts over them. None where `node` is not seen to.
fn without(new: &mut Rewrite, node: NodeId, axes: (usize, usize)) -> Option<NodeId> {
    let (zip_depth, depth) = axes;
    let NodeKind::Lift {
        producer,
        donor,
        zip_depth: zipped,
        depth: lifted,
    } = *new.plan.kind(node)
    else {
        // What is computed of constants is computed of them there.
        if !is_constant(&new.plan, node) {
            return None;
        }
        if list_depth(new.plan.ty(node)) == 0 {
            return Some(node);
        }
        let mut inputs = Vec::new();
        for slot in slots(new.plan.kind(node)) {
            inputs.push((slot.child, without(new, slot.child, axes)?));
        }
        let mut kind = map_children(new.plan.kind(node), &mut |child| {
            let found = inputs.iter().find(|(before, _)| *before == child);
            found.expect("every child is in a slot").1
        });
        if let NodeKind::Cast { depth: cast, .. } = &mut kind {
            *cast -= depth - zip_depth;
        }
        let ty = dropped(new.plan.ty(node), axes);
        return Some(new.add_like(kind, ty, node));
    };
    if zipped > zip_depth || lifted < depth {
        return None;
    }
    if (zipped, lifted) == axes {
        return Some(producer);
    }
    // The donor's levels before the axes are as they are; past them, the
    // donor is without them too.
    let donor = match lifted == depth {
        true => donor,
        false => without(new, donor, axes)?,
    };
    let ty = dropped(new.plan.ty(node), axes);
    let from = new.origin(node);
    let shallower = lifted - (depth - zip_depth);
    Some(lift(new, producer, donor, (zipped, shallower), ty, from))
}

/// A lift, made one with a lift under it where they can be, so that what it
/// repeats over is seen from outside.
fn lift(
    new: &mut Rewrite,
    producer: NodeId,
    donor: NodeId,
    (zip_depth, depth): (usize, usize),
    output_type: NqlType,
    from: NodeId,
) -> NodeId {
    if let NodeKind::Lift {
        producer: inner,
        donor: inner_donor,
        zip_depth: inner_zip,
        depth: inner_depth,
    } = *new.plan.kind(producer)
    {
        let one = inner_depth <= zip_depth
            && base(&new.plan, inner_donor, inner_depth) == base(&new.plan, donor, inner_depth);
        // Side by side, they are one lift.
        if one && inner_depth == zip_depth {
            return lift(new, inner, donor, (inner_zip, depth), output_type, from);
        }
        // Apart, the outer axes go outside.
        if one {
            let axes = (inner_zip, inner_depth);
            if let Some(rows) = without(new, donor, axes) {
                let by = inner_depth - inner_zip;
                let ty = dropped(&output_type, axes);
                let under = lift(new, inner, rows, (zip_depth - by, depth - by), ty, from);
                let kind = NodeKind::Lift {
                    producer: under,
                    donor,
                    zip_depth: inner_zip,
                    depth: inner_depth,
                };
                return new.add(kind, output_type, from);
            }
        }
    }
    let kind = NodeKind::Lift {
        producer,
        donor,
        zip_depth,
        depth,
    };
    new.add(kind, output_type, from)
}
