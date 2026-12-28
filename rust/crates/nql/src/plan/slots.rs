//! The slots of a node: the nodes it reads, in the order the text plan numbers
//! them (Python's `planner/lqp/visitor.py`).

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

/// A slot whose role is its attribute.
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
        NodeKind::FieldAccess { producer, .. } => vec![slot("producer", *producer)],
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
        NodeKind::Cast { operand, .. }
        | NodeKind::Aggregate { operand, .. }
        | NodeKind::HasValue { operand }
        | NodeKind::AssertPresent { operand, .. } => vec![slot("operand", *operand)],
    }
}

/// The nodes reachable from `root`, children before parents, each once: a
/// depth-first walk that takes a node's children in slot order. A node's
/// position in it is its `%N` in the text plan. Iterative, so a deep plan
/// does not overflow the stack.
pub fn post_order(plan: &Plan, root: NodeId) -> Vec<NodeId> {
    let mut order = Vec::new();
    let mut seen = vec![false; plan.len()];
    seen[root.index()] = true;
    // Each entry is a node, its slots, and how many of them were taken.
    let mut stack = vec![(root, slots(plan.kind(root)), 0)];
    while let Some((id, node_slots, taken)) = stack.last_mut() {
        if let Some(slot) = node_slots.get(*taken) {
            *taken += 1;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::test_support::{
        add_scan, add_struct, int_type, literal, minus_int, struct_of,
    };
    use crate::types::alignment::{Alignment, Origin};
    use crate::types::cardinality::Axis;

    fn roles(plan: &Plan, id: NodeId) -> Vec<(&'static str, String, NodeId)> {
        let slots = slots(plan.kind(id)).into_iter();
        slots.map(|s| (s.attribute, s.role, s.child)).collect()
    }

    #[test]
    fn a_functions_roles_are_its_parameters_names() {
        let mut plan = Plan::new();
        let one = literal(&mut plan, 1);
        let two = literal(&mut plan, 2);
        let difference = plan.add(
            NodeKind::Function {
                signature: minus_int(),
                arguments: vec![one, two],
            },
            int_type(),
        );

        assert_eq!(
            roles(&plan, difference),
            [
                ("arguments", "left".to_string(), one),
                ("arguments", "right".to_string(), two)
            ]
        );
    }

    #[test]
    fn a_projection_takes_its_value_before_its_input() {
        let mut plan = Plan::new();
        let axis = Axis {
            alignment: Alignment::new(Origin::CatalogEntry("xs".to_string())),
            optional: false,
        };
        let xs = add_scan(
            &mut plan,
            "xs",
            int_type().wrap(std::slice::from_ref(&axis)),
        );
        let one = literal(&mut plan, 1);
        let lifted = plan.add(
            NodeKind::Lift {
                producer: one,
                donor: xs,
                zip_depth: 0,
                depth: 1,
            },
            int_type().wrap(std::slice::from_ref(&axis)),
        );
        let row_type = struct_of(&[("n", int_type())]).wrap(std::slice::from_ref(&axis));
        let row = add_struct(&mut plan, &[("n", lifted)], row_type.clone());
        let step = plan.add(
            NodeKind::Projection {
                input: xs,
                value: row,
                depth: 1,
            },
            row_type,
        );

        assert_eq!(
            roles(&plan, step),
            [
                ("value", "value".to_string(), row),
                ("input", "input".to_string(), xs)
            ]
        );
        assert_eq!(roles(&plan, row), [("fields", "n".to_string(), lifted)]);
        assert_eq!(post_order(&plan, step), [one, xs, lifted, row, step]);
    }

    #[test]
    fn post_order_takes_a_shared_node_once_and_no_unreachable_one() {
        let mut plan = Plan::new();
        literal(&mut plan, 0);
        let one = literal(&mut plan, 1);
        let difference = plan.add(
            NodeKind::Function {
                signature: minus_int(),
                arguments: vec![one, one],
            },
            int_type(),
        );

        assert_eq!(post_order(&plan, difference), [one, difference]);
    }
}
