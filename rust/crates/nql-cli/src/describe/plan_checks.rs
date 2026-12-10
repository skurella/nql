//! Checks that hold for every plan the builder makes: a port of
//! `python/tests/plan_checks.py` without the plan-graph check (C6 adds it).
//! They look at the nodes reachable from the root only: the builder leaves
//! unused nodes (a step's donor, anything built before an error) in the
//! plan.

use std::collections::{HashMap, HashSet};

use nql::plan::builder::Built;
use nql::plan::node::{NodeId, NodeKind, Plan};
use nql::plan::slots::slots;
use nql::types::alignments::{alignments_of, first_lists};
use nql::types::cardinality::{Alignment, Minted, Origin};
use nql::types::element::Element;
use nql::types::ty::relative_field_type;

/// Run every check on `built`, which was built from `source`.
pub fn check_plan(source: &str, built: &Built) -> Result<(), String> {
    let nodes = reachable(&built.plan, built.root);
    check_every_node_has_a_span_in_the_query(source, built, &nodes)?;
    check_every_minted_alignment_is_introduced_by_exactly_one_node(source, &built.plan, &nodes)
}

/// The nodes reachable from `root`, in id order.
fn reachable(plan: &Plan, root: NodeId) -> Vec<NodeId> {
    let mut seen: HashSet<NodeId> = HashSet::new();
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if !seen.insert(node) {
            continue;
        }
        stack.extend(slots(plan.kind(node)).into_iter().map(|s| s.child));
    }
    let mut nodes: Vec<NodeId> = seen.into_iter().collect();
    nodes.sort();
    nodes
}

fn check_every_node_has_a_span_in_the_query(
    source: &str,
    built: &Built,
    nodes: &[NodeId],
) -> Result<(), String> {
    let length = source.chars().count();
    for node in nodes {
        let Some(span) = built.source_span(*node) else {
            return Err(format!("node {node:?} has no span in {source:?}"));
        };
        if !(span.start < span.end && span.end <= length) {
            return Err(format!(
                "node {node:?} has span {span:?}, outside a query of length {length}: {source:?}"
            ));
        }
    }
    Ok(())
}

/// Each minted alignment in the plan is minted by one node, as the kind its
/// origin says, and no node mints a catalog alignment.
fn check_every_minted_alignment_is_introduced_by_exactly_one_node(
    source: &str,
    plan: &Plan,
    nodes: &[NodeId],
) -> Result<(), String> {
    let mut minters: HashMap<Alignment, NodeId> = HashMap::new();
    for node in nodes {
        for (alignment, minted_as) in minted_by(plan, *node) {
            if alignment.origin != Origin::Minted(minted_as) {
                return Err(format!(
                    "{node:?} mints an alignment as {minted_as:?}, but its origin is {:?}: {source:?}",
                    alignment.origin
                ));
            }
            if minters.insert(alignment, *node).is_some() {
                return Err(format!(
                    "an alignment is minted twice (again by {node:?}): {source:?}"
                ));
            }
        }
    }
    for node in nodes {
        for alignment in alignments_of(plan.ty(*node)) {
            if matches!(alignment.origin, Origin::Minted(_)) && !minters.contains_key(&alignment) {
                return Err(format!(
                    "{node:?} has a minted alignment no node mints: {source:?}"
                ));
            }
        }
    }
    Ok(())
}

/// The alignments `node` mints, and what it mints each as.
fn minted_by(plan: &Plan, id: NodeId) -> Vec<(Alignment, Minted)> {
    let output_type = plan.ty(id);
    match plan.kind(id) {
        NodeKind::Filter { predicate, .. } => {
            // The filtered axis is the predicate's last.
            let filtered = plan.ty(*predicate).cardinality.len() - 1;
            vec![(
                output_type.cardinality[filtered].alignment.clone(),
                Minted::Rows,
            )]
        }
        NodeKind::Flatten { .. } => {
            let last = output_type.cardinality.last().expect("a flatten is a list");
            vec![(last.alignment.clone(), Minted::Rows)]
        }
        NodeKind::ListLiteral { depth, .. } => {
            // Every axis past the context, those inside struct fields included.
            let past_context = relative_field_type(output_type, &output_type.cardinality[..*depth]);
            alignments_of(&past_context)
                .into_iter()
                .map(|alignment| (alignment, Minted::Literal))
                .collect()
        }
        NodeKind::GroupBy { .. } => {
            let Element::Struct(group_struct) = &output_type.element else {
                panic!("a group's element is a struct");
            };
            let value_type = &group_struct.get_field("value").ty;
            let groups = output_type.cardinality.last().expect("a group is a list");
            vec![
                (groups.alignment.clone(), Minted::Groups),
                (value_type.cardinality[0].alignment.clone(), Minted::Value),
            ]
        }
        NodeKind::Aggregate { .. } => {
            // The first list on each path into its result, each alignment once.
            let depth = plan.context_depth(id);
            let output_per_row =
                relative_field_type(output_type, &output_type.cardinality[..depth]);
            let mut picked: Vec<Alignment> = Vec::new();
            for first in first_lists(&output_per_row) {
                let alignment = first.cardinality[0].alignment.clone();
                if !picked.contains(&alignment) {
                    picked.push(alignment);
                }
            }
            picked
                .into_iter()
                .map(|alignment| (alignment, Minted::Picked))
                .collect()
        }
        _ => Vec::new(),
    }
}
