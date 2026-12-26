//! The slots of a node: the nodes it reads, in the order the text plan
//! numbers them (Python's `planner/lqp/visitor.py`).

use crate::plan::node::{NodeId, NodeKind, Plan};

/// One slot of a node: the `attribute`, the name of the node's field holding
/// the slot (`"fields"` for every struct field, `"elements"` for every list
/// literal element, `"arguments"` for every argument of a function), the
/// slot's `role` (a struct field's name, a list literal element's index, the
/// name of an argument's parameter, otherwise the attribute), and the `child`
/// node in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Slot {
    pub attribute: &'static str,
    pub role: String,
    pub child: NodeId,
}

fn slot(attribute: &'static str, child: NodeId) -> Slot {
    Slot {
        attribute,
        role: attribute.to_string(),
        child,
    }
}

/// `kind`'s slots, in the order the text plan numbers them.
pub fn slots(kind: &NodeKind) -> Vec<Slot> {
    match kind {
        NodeKind::Literal { .. } | NodeKind::Scan { .. } => Vec::new(),
        NodeKind::Struct { fields } => fields
            .iter()
            .map(|(name, child)| Slot {
                attribute: "fields",
                role: name.clone(),
                child: *child,
            })
            .collect(),
        NodeKind::Projection { input, value, .. } => {
            vec![slot("value", *value), slot("input", *input)]
        }
        NodeKind::ListLiteral { elements, .. } => elements
            .iter()
            .enumerate()
            .map(|(index, child)| Slot {
                attribute: "elements",
                role: index.to_string(),
                child: *child,
            })
            .collect(),
        NodeKind::Lookup(lookup) => lookup
            .children()
            .into_iter()
            .map(|(attribute, child)| slot(attribute, child))
            .collect(),
        NodeKind::FieldAccess { producer, .. } | NodeKind::Link { producer, .. } => {
            vec![slot("producer", *producer)]
        }
        NodeKind::Lift {
            producer, donor, ..
        } => vec![slot("producer", *producer), slot("donor", *donor)],
        NodeKind::Filter { input, predicate } => {
            vec![slot("input", *input), slot("predicate", *predicate)]
        }
        NodeKind::GroupBy { input, key } => vec![slot("input", *input), slot("key", *key)],
        NodeKind::Flatten { input } => vec![slot("input", *input)],
        NodeKind::Function {
            signature,
            arguments,
        } => signature
            .signature()
            .parameters
            .iter()
            .zip(arguments)
            .map(|(parameter, child)| Slot {
                attribute: "arguments",
                role: parameter.name.to_string(),
                child: *child,
            })
            .collect(),
        NodeKind::Coalesce { value, fallback } => {
            vec![slot("value", *value), slot("fallback", *fallback)]
        }
        NodeKind::Dynamic(node) => node
            .children()
            .into_iter()
            .map(|(attribute, child)| slot(attribute, child))
            .collect(),
        NodeKind::StructType {
            names, arguments, ..
        } => names
            .iter()
            .zip(arguments)
            .map(|(name, child)| Slot {
                attribute: "arguments",
                role: name.clone(),
                child: *child,
            })
            .collect(),
        NodeKind::Cast { operand, .. }
        | NodeKind::Aggregate { operand, .. }
        | NodeKind::HasValue { operand } => vec![slot("operand", *operand)],
        NodeKind::Apply { arguments, .. } => arguments
            .iter()
            .enumerate()
            .map(|(index, child)| Slot {
                attribute: "arguments",
                role: index.to_string(),
                child: *child,
            })
            .collect(),
        NodeKind::Placeholder => Vec::new(),
        NodeKind::Recurse {
            start,
            step,
            key,
            max_depth,
            ..
        } => {
            let mut slots = vec![slot("start", *start), slot("step", *step)];
            slots.extend(key.map(|key| slot("key", key)));
            slots.extend(max_depth.map(|max| slot("max_depth", max)));
            slots
        }
    }
}

/// The nodes reachable from `root`, children before parents, each once: a
/// depth-first walk visiting a node's children in slot order. Iterative, so
/// a deep plan does not overflow the stack.
pub fn post_order(plan: &Plan, root: NodeId) -> Vec<NodeId> {
    let mut seen = vec![false; plan.len()];
    let mut order = Vec::new();
    // Each entry is a node and how many of its slots were visited so far.
    let mut stack: Vec<(NodeId, Vec<Slot>, usize)> = Vec::new();
    seen[root.index()] = true;
    stack.push((root, slots(plan.kind(root)), 0));
    while let Some((id, node_slots, next)) = stack.last_mut() {
        if let Some(slot) = node_slots.get(*next) {
            *next += 1;
            let child = slot.child;
            if !seen[child.index()] {
                seen[child.index()] = true;
                stack.push((child, slots(plan.kind(child)), 0));
            }
        } else {
            order.push(*id);
            stack.pop();
        }
    }
    order
}
