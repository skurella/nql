//! Checks that hold for every plan the builder makes: those of
//! `python/tests/plan_checks.py`. They look at the nodes reachable from the
//! root only.

use std::collections::{HashMap, HashSet};

use nql::plan::builder::Built;
use nql::plan::format::format_lqp;
use nql::plan::node::{NodeId, NodeKind, Plan};
use nql::plan::slots::slots;
use nql::tooling::plan_graph;
use nql::types::alignment::{Alignment, Minted, Origin};
use nql::types::nql_type::relative_field_type;
use nql::types::type_text::TypeFormatter;
use serde_json::Value as Json;

/// Run every check on `built`, which was built from `source`. Panics where one
/// fails.
pub(super) fn check_plan(source: &str, built: &Built) {
    check_graph_matches_text_plan(built);
    let nodes = reachable(&built.plan, built.root);
    check_every_node_has_a_span_in_the_query(source, built, &nodes);
    check_every_minted_alignment_is_introduced_by_exactly_one_node(&built.plan, &nodes);
}

/// Node %N of the graph is line %N of `format_lqp`: same kind, same type, and
/// its edges come from the line's references in order.
fn check_graph_matches_text_plan(built: &Built) {
    let spans = |node| built.source_span(node);
    let mut type_formatter = TypeFormatter::default();
    let graph = plan_graph(&built.plan, built.root, spans, &mut type_formatter);
    let text = format_lqp(&built.plan, built.root, &mut TypeFormatter::default());
    let lines: Vec<&str> = text.lines().collect();
    let nodes = graph["nodes"].as_array().expect("a graph has nodes");
    let edges = graph["edges"].as_array().expect("a graph has edges");
    assert_eq!(nodes.len(), lines.len(), "another number of nodes");
    assert_eq!(graph["root"], Json::from(lines.len() - 1));
    for (number, (node, line)) in nodes.iter().zip(lines).enumerate() {
        let (head, type_text) = line.rsplit_once(" : ").expect("a line has a type");
        let (_, expression) = head.split_once(" = ").expect("a line has a number");
        let kind = expression.split(' ').next().expect("a line has a kind");
        assert_eq!(node["id"], Json::from(number));
        assert_eq!(node["kind"], kind, "{line}");
        assert_eq!(node["type"], type_text, "{line}");
        let axes = match type_text.rsplit_once(" @ ") {
            Some((_, axes)) if type_text.ends_with(')') => axes,
            _ => "()",
        };
        let names: Vec<&str> = axes
            .split(|c: char| !c.is_ascii_uppercase())
            .filter(|name| !name.is_empty())
            .collect();
        assert_eq!(node["alignments"], Json::from(names), "{line}");
        let sources: Vec<u64> = edges
            .iter()
            .filter(|edge| edge["target"] == node["id"])
            .map(|edge| edge["source"].as_u64().expect("a source is a node"))
            .collect();
        // A literal's or a key's text may hold a `%`.
        let references = match kind {
            "literal" | "scan" => Vec::new(),
            _ => references(expression),
        };
        assert_eq!(sources, references, "{line}");
    }
}

/// The numbers N of the `%N` references in `expression`, in order. The `%` of
/// the operator has no number.
fn references(expression: &str) -> Vec<u64> {
    let after_percents = expression.split('%').skip(1);
    after_percents
        .filter_map(|rest| {
            let digits = rest.split(|c: char| !c.is_ascii_digit()).next();
            digits.and_then(|digits| digits.parse().ok())
        })
        .collect()
}

/// The nodes reachable from `root`, in id order.
fn reachable(plan: &Plan, root: NodeId) -> Vec<NodeId> {
    let mut seen: HashSet<NodeId> = HashSet::new();
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if seen.insert(node) {
            stack.extend(slots(plan.kind(node)).into_iter().map(|slot| slot.child));
        }
    }
    let mut nodes: Vec<NodeId> = seen.into_iter().collect();
    nodes.sort_unstable();
    nodes
}

fn check_every_node_has_a_span_in_the_query(source: &str, built: &Built, nodes: &[NodeId]) {
    let length = source.chars().count();
    for &node in nodes {
        let kind = built.plan.kind(node);
        let span = built
            .source_span(node)
            .unwrap_or_else(|| panic!("a node has no span: {kind:?}"));
        assert!(span.start < span.end, "an empty span {span:?} of {kind:?}");
        assert!(
            span.end <= length,
            "a span {span:?} past the query of {kind:?}"
        );
    }
}

/// Each minted alignment in the plan is minted by one node, as the kind its
/// origin says, and no node mints a catalog alignment.
fn check_every_minted_alignment_is_introduced_by_exactly_one_node(plan: &Plan, nodes: &[NodeId]) {
    let mut minters: HashMap<Alignment, NodeId> = HashMap::new();
    for &node in nodes {
        for (alignment, minted_as) in minted_by(plan, node) {
            assert!(
                *alignment.origin() == Origin::Minted(minted_as),
                "{node:?} mints an alignment of another origin as {minted_as:?}"
            );
            let earlier = minters.insert(alignment, node);
            assert!(earlier.is_none(), "an alignment is minted twice");
        }
    }
    for &node in nodes {
        for alignment in plan.output_type(node).alignments() {
            if let Origin::Minted(_) = alignment.origin() {
                assert!(
                    minters.contains_key(&alignment),
                    "{node:?} has a minted alignment no node mints"
                );
            }
        }
    }
}

/// The alignments `node` mints, and what it mints each as.
fn minted_by(plan: &Plan, node: NodeId) -> Vec<(Alignment, Minted)> {
    let output_type = plan.output_type(node);
    let cardinality = output_type.cardinality();
    match plan.kind(node) {
        NodeKind::Filter { predicate, .. } => {
            // The filtered axis is the predicate's last.
            let filtered = plan.output_type(*predicate).depth() - 1;
            vec![(cardinality[filtered].alignment.clone(), Minted::Rows)]
        }
        NodeKind::Flatten { .. } => {
            let last = cardinality.last().expect("a flatten is a list");
            vec![(last.alignment.clone(), Minted::Rows)]
        }
        NodeKind::ListLiteral { depth, .. } => {
            // Every axis past the context, those inside struct fields included.
            let past_context = relative_field_type(output_type, &cardinality[..*depth]);
            let alignments = past_context.alignments().into_iter();
            alignments
                .map(|alignment| (alignment, Minted::Literal))
                .collect()
        }
        NodeKind::GroupBy { .. } => {
            let group_struct = output_type.struct_element();
            let value = group_struct.field("value").expect("a group has a value");
            let groups = cardinality.last().expect("a group is a list");
            let values = value.field_type.cardinality();
            vec![
                (groups.alignment.clone(), Minted::Groups),
                (values[0].alignment.clone(), Minted::Value),
            ]
        }
        NodeKind::Aggregate { .. } => {
            // The first list on each path into its result, each alignment once.
            let depth = plan.context_depth(node);
            let output_per_row = relative_field_type(output_type, &cardinality[..depth]);
            let mut picked: Vec<Alignment> = Vec::new();
            for first in output_per_row.first_lists() {
                let alignment = first.cardinality()[0].alignment.clone();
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
