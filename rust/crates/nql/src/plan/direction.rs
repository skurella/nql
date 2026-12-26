//! Directions (`desc`, `asc`): a direction belongs to a list, and only `sort`
//! reads it. It is found by following the plan from a list to where it was
//! marked: whatever gives back a list's own elements keeps it, and a value
//! computed from them is a new list, ascending.

use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::plan::ops::Operation;
use crate::types::ty::list_depth;

/// Whether the list at `level` (0 outermost) of the value of `node` is marked
/// descending.
pub fn descending(plan: &Plan, node: NodeId, level: usize) -> bool {
    match plan.kind(node) {
        NodeKind::Apply {
            operation,
            arguments,
            depth,
        } => match operation {
            Operation::Direct { descending: marked } => {
                if level + 1 == list_depth(plan.ty(node)) {
                    *marked
                } else {
                    descending(plan, arguments[0], level)
                }
            }
            Operation::Sort { .. } | Operation::Slice { .. } | Operation::Distinct => {
                descending(plan, arguments[0], level)
            }
            // The lists inside the element picked keep theirs.
            Operation::Index => level >= *depth && descending(plan, arguments[0], level + 1),
            _ => false,
        },
        NodeKind::Filter { input, .. } => descending(plan, *input, level),
        NodeKind::Cast {
            operand,
            conversion: None,
            ..
        } => descending(plan, *operand, level),
        NodeKind::Aggregate { signature, operand } => {
            signature.declared_by.name() == "single"
                && level >= plan.context_depth(node)
                && descending(plan, *operand, level + 1)
        }
        NodeKind::Projection { value, .. } => descending(plan, *value, level),
        NodeKind::Lift {
            producer,
            zip_depth,
            depth,
            ..
        } => level >= *depth && descending(plan, *producer, level - depth + zip_depth),
        // A field that holds a list shows that list's direction; a field's
        // values across the rows are a new list.
        NodeKind::FieldAccess {
            producer,
            field_name,
        } => {
            let rows = list_depth(plan.ty(*producer));
            if level < rows {
                return false;
            }
            match built_field(plan, *producer, field_name) {
                Some((field, struct_depth)) => descending(plan, field, struct_depth + level - rows),
                None => false,
            }
        }
        _ => false,
    }
}

/// The node that gives field `name` of the structs `node` holds, and the
/// number of list levels of that struct node, if a struct in the plan builds
/// them.
fn built_field(plan: &Plan, node: NodeId, name: &str) -> Option<(NodeId, usize)> {
    match plan.kind(node) {
        NodeKind::Struct { fields } => fields
            .iter()
            .find(|(field, _)| field == name)
            .map(|(_, child)| (*child, list_depth(plan.ty(node)))),
        NodeKind::Projection { value, .. } => built_field(plan, *value, name),
        NodeKind::Filter { input, .. } => built_field(plan, *input, name),
        NodeKind::Cast {
            operand,
            conversion: None,
            ..
        } => built_field(plan, *operand, name),
        NodeKind::Apply {
            operation: Operation::Sort { .. } | Operation::Slice { .. },
            arguments,
            ..
        } => built_field(plan, arguments[0], name),
        _ => None,
    }
}
