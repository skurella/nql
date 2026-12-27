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
//! A field read from a lift is a lift of the field too, but by itself it stays
//! as it is, so that a filter by key is still found (`push_down`): it is moved
//! only with what reads it.
//!
//! An error value may so be computed for a context with no rows, where nothing
//! reads it.

use super::matching::{rewrite, Rewrite, Rewritten};
use crate::plan::dynamic::DynamicNode;
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::plan::ops::Operation;
use crate::plan::slots::{map_children, slots};
use crate::types::ty::{
    cardinality_of, effective_field_type, element_of, list_depth, same_type, struct_element, wrap,
    NqlType,
};

/// Rewrites the plan below `root` so that no node repeats work over rows that
/// its inputs do not depend on.
pub fn lifted_out(plan: &Plan, root: NodeId) -> Rewritten {
    rewrite(plan, root, |new, kind, output_type, id| {
        Some(settle(new, kind.clone(), output_type.clone(), id))
    })
}

/// Rewrites a table of a database read for each row of a context, which
/// repeats one struct there, as the table read once and lifted: a view keeps a
/// table as one source.
pub fn tables_once(plan: &Plan, root: NodeId) -> Rewritten {
    rewrite(plan, root, |new, kind, output_type, id| {
        let NodeKind::Link {
            producer,
            link,
            request,
        } = kind
        else {
            return None;
        };
        if !link.to.is_empty() || !link.on.is_empty() {
            return None;
        }
        let of = lifted(new, *producer)?;
        let once = of.zip_depth == 0 && list_depth(new.plan.ty(of.producer)) == 0;
        if !once {
            return None;
        }
        let axes = (0, of.depth);
        let kind = NodeKind::Link {
            producer: of.producer,
            link: link.clone(),
            request: request.clone(),
        };
        let table = new.add(kind, dropped(output_type, axes), id);
        let ty = output_type.clone();
        Some(lift(new, table, of.donor, axes, ty, id))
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
    let read = matches!(kind, NodeKind::FieldAccess { .. });
    let moved = match read {
        true => None,
        false => hoisted(new, &kind, &output_type, from),
    };
    match moved {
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
        NodeKind::Dynamic(node) => {
            let depth_of = |node: NodeId| list_depth(plan.ty(node));
            match node {
                DynamicNode::Field { producer, .. } => depth_of(*producer),
                DynamicNode::Elements { input } | DynamicNode::Collect { input, .. } => {
                    depth_of(*input)
                }
                DynamicNode::Cast { depth, .. } => *depth,
                DynamicNode::Entries { operand } | DynamicNode::KindOf { operand } => {
                    depth_of(*operand)
                }
            }
        }
        // Reads are not moved: a context with no rows reads nothing.
        NodeKind::Link { .. }
        | NodeKind::Lookup(_)
        | NodeKind::Scan { .. }
        | NodeKind::Target { .. }
        | NodeKind::Literal { .. }
        | NodeKind::Lift { .. }
        | NodeKind::StructType { .. }
        | NodeKind::Placeholder
        | NodeKind::Recurse { .. } => return None,
    })
}

/// A lift's parts.
#[derive(Clone, Copy)]
struct Lifted {
    producer: NodeId,
    donor: NodeId,
    zip_depth: usize,
    depth: usize,
}

/// `node` as a lift: one, or a field read from one, which is a lift of the
/// field read from its producer.
fn lifted(new: &mut Rewrite, node: NodeId) -> Option<Lifted> {
    match new.plan.kind(node).clone() {
        NodeKind::Lift {
            producer,
            donor,
            zip_depth,
            depth,
        } => Some(Lifted {
            producer,
            donor,
            zip_depth,
            depth,
        }),
        NodeKind::FieldAccess {
            producer,
            field_name,
        } => {
            let of = lifted(new, producer)?;
            let key = (of.producer, field_name);
            if let Some(&read) = new.fields.get(&key) {
                return Some(Lifted {
                    producer: read,
                    ..of
                });
            }
            let rows_type = new.plan.ty(of.producer);
            let field = &struct_element(rows_type).field(&key.1)?.ty;
            let ty = effective_field_type(field, rows_type);
            let kind = NodeKind::FieldAccess {
                producer: of.producer,
                field_name: key.1.clone(),
            };
            let read = new.add_like(kind, ty, node);
            new.fields.insert(key, read);
            Some(Lifted {
                producer: read,
                ..of
            })
        }
        _ => None,
    }
}

/// The node of `kind` computed once over some axes all its inputs are lifted
/// over, and lifted after; None where there are none.
fn hoisted(
    new: &mut Rewrite,
    kind: &NodeKind,
    output_type: &NqlType,
    from: NodeId,
) -> Option<NodeId> {
    // The axes `zip_depth..depth` that every input repeats over. A constant is
    // a lift with `zip_depth` 0, so what is made of constants alone moves too.
    let mut depth = row_depth(&new.plan, kind, output_type)?;
    let mut zip_depth = 0;
    let mut inputs = Vec::new();
    for slot in slots(kind) {
        let lift = lifted(new, slot.child)?;
        zip_depth = zip_depth.max(lift.zip_depth);
        depth = depth.min(lift.depth);
        inputs.push((slot.child, lift));
    }
    if zip_depth >= depth {
        return None;
    }

    // The lifts are all to the rows of one context: that of one with the most
    // rows zipped, whose donor the result is lifted to.
    let donor = inputs
        .iter()
        .find(|(_, lift)| lift.zip_depth == zip_depth)?
        .1
        .donor;
    let context = base(&new.plan, donor, depth);
    for (_, lift) in &inputs {
        if base(&new.plan, lift.donor, depth) != context {
            return None;
        }
    }

    // The node over its inputs without those axes, lifted over them.
    let mut moved = Vec::new();
    for (child, lift) in inputs {
        moved.push((child, without(new, child, lift, (zip_depth, depth))?));
    }
    let mut core = map_children(kind, &mut |child| {
        let found = moved.iter().find(|(before, _)| *before == child);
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
        | NodeKind::Apply { depth, .. }
        | NodeKind::Dynamic(DynamicNode::Cast { depth, .. }) => *depth -= by,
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

/// The value of `node`, which is the lift `of`, without the axes
/// `zip_depth..depth`, which it repeats over: what `node` lifts over them.
/// None where it is not seen to.
fn without(new: &mut Rewrite, node: NodeId, of: Lifted, axes: (usize, usize)) -> Option<NodeId> {
    let (zip_depth, depth) = axes;
    if of.zip_depth > zip_depth || of.depth < depth {
        return None;
    }
    if (of.zip_depth, of.depth) == axes {
        return Some(of.producer);
    }
    // The donor's levels before the axes are as they are; past them, the
    // donor is without them too.
    let donor = match of.depth == depth {
        true => of.donor,
        false => {
            let inner = lifted(new, of.donor)?;
            without(new, of.donor, inner, axes)?
        }
    };
    let ty = dropped(new.plan.ty(node), axes);
    let from = new.origin(node);
    let shallower = of.depth - (depth - zip_depth);
    let zips = (of.zip_depth, shallower);
    Some(lift(new, of.producer, donor, zips, ty, from))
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
    // A donor that lifts what depends on no row gives the rows of its own
    // donor, which need not be made for it.
    let mut donor = donor;
    while let Some(under) = lifted(new, donor) {
        if under.zip_depth != 0 || depth > under.depth {
            break;
        }
        donor = under.donor;
    }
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
            let rows = lifted(new, donor).and_then(|of| without(new, donor, of, axes));
            if let Some(rows) = rows {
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
