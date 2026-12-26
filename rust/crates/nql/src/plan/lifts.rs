//! Moves work that does not depend on the row below the lift that brings its
//! operands into the rows: `sum(lift(x))` is `lift(sum(x))`. In
//! `xs.(x / sum(xs))` the list `xs` is then summed once, not copied into each
//! of its rows and summed there, which is quadratic.
//!
//! An operation that works row by row on the first `k` axes of its operands
//! does the same work in every row a lift repeats them in. So where every
//! operand is a lift to the same rows (docs/implementation/lifts.md), of
//! depth `d` at most `k`, the operation can be done on the producers, at the
//! first `k - d + z` of their axes, and its result lifted once. A lift with
//! zip depth `z = 0` depends on no row at all, so it goes with any other, as
//! a constant does.
//!
//! Values stay as they are, null, empty and error ones included: the lift
//! still gives the donor's nulls and errors, what the operation gives of a
//! producer's is what it gave of each copy, and an error value that no row
//! takes is in no result.
//!
//! The plan is built again, children before parents, so that the executor's
//! order of nodes holds. Plans with `recurse` are left as they are.

use std::collections::HashMap;

use crate::plan::builder::Built;
use crate::plan::dynamic::DynamicNode;
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::plan::slots::post_order;
use crate::types::cardinality::{same_cardinality, Cardinality};
use crate::types::ty::{
    cardinality_of, effective_field_type, element_of, list_depth, struct_element, wrap, NqlType,
};

/// Rewrites the plan of `built`.
pub fn lift_late(built: &mut Built) {
    let old = &built.plan;
    let recurses = old
        .nodes
        .iter()
        .any(|node| matches!(node.kind, NodeKind::Recurse { .. }));
    if recurses {
        return;
    }
    // Every node the root reads, and every one the query's text is shown by.
    let mut wanted: Vec<NodeId> = built.named_nodes();
    wanted.push(built.root);
    let mut rewrite = Rewrite::default();
    let mut new_of: HashMap<NodeId, NodeId> = HashMap::new();
    for root in wanted {
        for id in post_order(old, root) {
            if new_of.contains_key(&id) {
                continue;
            }
            let node = old.node(id);
            let mut kind = node.kind.clone();
            for_each_child(&mut kind, &mut |child| *child = new_of[child]);
            let span = built.source_span(id);
            let new = rewrite.emit(kind, node.output_type.clone(), span);
            if let Some(written) = old.written.get(&id) {
                rewrite.plan.written.insert(new, *written);
            }
            new_of.insert(id, new);
        }
    }
    let spans = rewrite.spans;
    built.replace(rewrite.plan, spans, &new_of);
}

#[derive(Default)]
struct Rewrite {
    plan: Plan,
    spans: Vec<Option<crate::syntax::span::Span>>,
    /// The lifts and field reads made so far, so that each is made once.
    lifts: HashMap<(NodeId, NodeId, usize, usize), NodeId>,
    fields: HashMap<(NodeId, String), NodeId>,
}

/// A lift's parts.
#[derive(Clone, Copy)]
struct Lifted {
    producer: NodeId,
    donor: NodeId,
    zip_depth: usize,
    depth: usize,
}

type Spanned = Option<crate::syntax::span::Span>;

impl Rewrite {
    fn add(&mut self, kind: NodeKind, output_type: NqlType, span: Spanned) -> NodeId {
        let id = self.plan.add(kind, output_type);
        self.spans.push(span);
        id
    }

    /// `node` as a lift: one, or a field read from one, which is a lift of
    /// the field read from its producer. Such a read is moved only for what
    /// reads it: by itself it stays, so that a filter by key is still found
    /// (`optimize::push_down`).
    fn lifted(&mut self, node: NodeId) -> Option<Lifted> {
        match self.plan.kind(node).clone() {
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
                let of = self.lifted(producer)?;
                let record = struct_element(self.plan.ty(of.producer));
                let field = record.field(&field_name)?.ty.clone();
                let ty = effective_field_type(&field, self.plan.ty(of.producer));
                let read = NodeKind::FieldAccess {
                    producer: of.producer,
                    field_name,
                };
                let span = self.spans[node.index()];
                let producer = self.emit(read, ty, span);
                Some(Lifted { producer, ..of })
            }
            _ => None,
        }
    }

    /// The node of `kind`, of type `output_type`, whose children are in the
    /// new plan: below the lifts of its operands where it can be.
    fn emit(&mut self, kind: NodeKind, output_type: NqlType, span: Spanned) -> NodeId {
        if let NodeKind::Lift {
            producer,
            donor,
            zip_depth,
            depth,
        } = kind
        {
            return self.lift(producer, donor, zip_depth, depth, output_type, span);
        }
        if let Some(moved) = self.below(&kind, &output_type, span) {
            return moved;
        }
        if let NodeKind::FieldAccess {
            producer,
            field_name,
        } = &kind
        {
            let key = (*producer, field_name.clone());
            if let Some(existing) = self.fields.get(&key) {
                return *existing;
            }
            let id = self.add(kind, output_type, span);
            self.fields.insert(key, id);
            return id;
        }
        self.add(kind, output_type, span)
    }

    fn lift(
        &mut self,
        producer: NodeId,
        mut donor: NodeId,
        zip_depth: usize,
        depth: usize,
        output_type: NqlType,
        span: Spanned,
    ) -> NodeId {
        // A donor that is itself a lift of what depends on no row gives the
        // rows of its own donor, which need not be made for it.
        while let Some(inner) = self.lifted(donor) {
            if inner.zip_depth != 0 || depth > inner.depth {
                break;
            }
            donor = inner.donor;
        }
        let key = (producer, donor, zip_depth, depth);
        if let Some(existing) = self.lifts.get(&key) {
            if *self.plan.ty(*existing) == output_type {
                return *existing;
            }
        }
        let kind = NodeKind::Lift {
            producer,
            donor,
            zip_depth,
            depth,
        };
        let id = self.add(kind, output_type, span);
        self.lifts.insert(key, id);
        id
    }

    /// `kind` done on the producers of its operands' lifts and lifted, where
    /// all its operands are lifts to the same rows.
    fn below(&mut self, kind: &NodeKind, output_type: &NqlType, span: Spanned) -> Option<NodeId> {
        let rows = self.rows_of(kind, output_type)?;
        let mut kind = kind.clone();
        let mut operands: Vec<NodeId> = Vec::new();
        for_each_child(&mut kind, &mut |child| operands.push(*child));
        let lifts: Vec<Lifted> = operands
            .iter()
            .map(|operand| self.lifted(*operand))
            .collect::<Option<_>>()?;
        // The lift the others go with: one that zips rows, or else the
        // shallowest; of those the one with the most lists, which a free
        // operand can be lifted to.
        let anchor = *lifts.iter().max_by_key(|l| {
            let lists = list_depth(self.plan.ty(l.producer));
            (l.zip_depth, usize::MAX - l.depth, lists)
        })?;
        let Lifted {
            donor,
            zip_depth,
            depth,
            ..
        } = anchor;
        if rows < depth {
            return None;
        }
        for other in &lifts {
            let same = other.donor == donor && other.zip_depth == zip_depth;
            let same = same && other.depth == depth;
            let free = other.zip_depth == 0 && other.depth >= depth;
            if !same && !free {
                return None;
            }
        }

        // The operands as they are in the producers' rows.
        let base = self.plan.ty(anchor.producer).clone();
        let mut moved: HashMap<NodeId, NodeId> = HashMap::new();
        for (operand, lift) in operands.iter().zip(&lifts) {
            let same = lift.donor == donor && lift.zip_depth == zip_depth && lift.depth == depth;
            let node = if same {
                lift.producer
            } else {
                // A free one is lifted to the anchor's producer instead.
                let levels = zip_depth + lift.depth - depth;
                if levels == 0 {
                    lift.producer
                } else {
                    if list_depth(&base) < levels {
                        return None;
                    }
                    let mut axes: Cardinality = cardinality_of(&base)[..levels].to_vec();
                    let producer_type = self.plan.ty(lift.producer).clone();
                    axes.extend(cardinality_of(&producer_type));
                    let ty = wrap(element_of(&producer_type).clone(), &axes);
                    self.lift(lift.producer, anchor.producer, 0, levels, ty, span)
                }
            };
            moved.insert(*operand, node);
        }
        // Operands at one cardinality stay at one.
        if at_one_cardinality(&kind) {
            let mut nodes = moved
                .values()
                .map(|node| cardinality_of(self.plan.ty(*node)));
            let first = nodes.next()?;
            if nodes.any(|other| !same_cardinality(&first, &other)) {
                return None;
            }
        }
        for_each_child(&mut kind, &mut |child| *child = moved[child]);
        set_rows(&mut kind, rows - depth + zip_depth);

        // The result without the levels the lift adds.
        let axes = cardinality_of(output_type);
        let mut inner_axes: Cardinality = cardinality_of(&base).get(..zip_depth)?.to_vec();
        inner_axes.extend_from_slice(axes.get(depth..)?);
        let inner_type = wrap(element_of(output_type).clone(), &inner_axes);
        let inner = self.emit(kind, inner_type, span);
        Some(self.lift(inner, donor, zip_depth, depth, output_type.clone(), span))
    }

    /// The number of axes of its operands `kind` works row by row on; None
    /// for what is not moved.
    fn rows_of(&self, kind: &NodeKind, output_type: &NqlType) -> Option<usize> {
        let depth_of = |node: NodeId| list_depth(self.plan.ty(node));
        let output = list_depth(output_type);
        Some(match kind {
            NodeKind::Function { .. } | NodeKind::Coalesce { .. } | NodeKind::HasValue { .. } => {
                output
            }
            NodeKind::Struct { fields } if !fields.is_empty() => output,
            NodeKind::ListLiteral { depth, .. }
            | NodeKind::Projection { depth, .. }
            | NodeKind::Cast { depth, .. }
            | NodeKind::Apply { depth, .. } => *depth,
            NodeKind::Filter { predicate, .. } => depth_of(*predicate).checked_sub(1)?,
            NodeKind::GroupBy { .. } | NodeKind::Flatten { .. } => output.checked_sub(1)?,
            NodeKind::Aggregate { operand, .. } => {
                let operand = cardinality_of(self.plan.ty(*operand));
                crate::plan::node::aggregate_context_depth(&cardinality_of(output_type), &operand)
            }
            NodeKind::Dynamic(node) => match node {
                DynamicNode::Field { producer, .. } => depth_of(*producer),
                DynamicNode::Elements { input } | DynamicNode::Collect { input, .. } => {
                    depth_of(*input)
                }
                DynamicNode::Cast { depth, .. } => *depth,
                DynamicNode::Entries { operand } | DynamicNode::KindOf { operand } => {
                    depth_of(*operand)
                }
            },
            // A link reads its source, which may fail where no row asks; a
            // lookup and a scan read too.
            NodeKind::Link { .. }
            | NodeKind::Lookup(_)
            | NodeKind::Scan { .. }
            | NodeKind::Literal { .. }
            | NodeKind::Struct { .. }
            | NodeKind::Lift { .. }
            | NodeKind::StructType { .. }
            | NodeKind::FieldAccess { .. }
            | NodeKind::Placeholder
            | NodeKind::Recurse { .. } => return None,
        })
    }
}

/// Whether the operands of `kind` all have one cardinality.
fn at_one_cardinality(kind: &NodeKind) -> bool {
    matches!(kind, NodeKind::Function { .. } | NodeKind::Coalesce { .. })
}

/// Sets the number of axes `kind` works row by row on, where it says.
fn set_rows(kind: &mut NodeKind, rows: usize) {
    match kind {
        NodeKind::ListLiteral { depth, .. }
        | NodeKind::Projection { depth, .. }
        | NodeKind::Cast { depth, .. }
        | NodeKind::Apply { depth, .. }
        | NodeKind::Dynamic(DynamicNode::Cast { depth, .. }) => *depth = rows,
        _ => {}
    }
}

/// `edit` on each node `kind` names.
fn for_each_child(kind: &mut NodeKind, edit: &mut dyn FnMut(&mut NodeId)) {
    match kind {
        NodeKind::Literal { .. } | NodeKind::Scan { .. } | NodeKind::Placeholder => {}
        NodeKind::Struct { fields } => fields.iter_mut().for_each(|(_, field)| edit(field)),
        NodeKind::Projection { input, value, .. } => {
            edit(value);
            edit(input);
        }
        NodeKind::ListLiteral { elements, .. } => elements.iter_mut().for_each(edit),
        NodeKind::FieldAccess { producer, .. } | NodeKind::Link { producer, .. } => edit(producer),
        NodeKind::Lift {
            producer, donor, ..
        } => {
            edit(producer);
            edit(donor);
        }
        NodeKind::Filter { input, predicate } => {
            edit(input);
            edit(predicate);
        }
        NodeKind::GroupBy { input, key } => {
            edit(input);
            edit(key);
        }
        NodeKind::Flatten { input } => edit(input),
        NodeKind::Function { arguments, .. }
        | NodeKind::StructType { arguments, .. }
        | NodeKind::Apply { arguments, .. } => arguments.iter_mut().for_each(edit),
        NodeKind::Aggregate { operand, .. }
        | NodeKind::Cast { operand, .. }
        | NodeKind::HasValue { operand } => edit(operand),
        NodeKind::Lookup(lookup) => lookup.for_each_child(edit),
        NodeKind::Coalesce { value, fallback } => {
            edit(value);
            edit(fallback);
        }
        NodeKind::Dynamic(node) => match node {
            DynamicNode::Field { producer, .. } => edit(producer),
            DynamicNode::Elements { input } => edit(input),
            DynamicNode::Collect { input, value } => {
                edit(value);
                edit(input);
            }
            DynamicNode::Cast { operand, .. }
            | DynamicNode::Entries { operand }
            | DynamicNode::KindOf { operand } => edit(operand),
        },
        NodeKind::Recurse {
            start,
            frontier,
            step,
            candidates,
            key,
            max_depth,
            ..
        } => {
            for node in [start, frontier, step, candidates] {
                edit(node);
            }
            key.iter_mut().chain(max_depth.iter_mut()).for_each(edit);
        }
    }
}
