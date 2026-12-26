//! Checks that hold for every plan the builder makes: a port of
//! `python/tests/plan_checks.py`.
//! They look at the nodes reachable from the root only: the builder leaves
//! unused nodes (a step's donor, anything built before an error) in the
//! plan.

use std::collections::{HashMap, HashSet};

use nql::plan::builder::Built;
use nql::plan::dynamic::DynamicNode;
use nql::plan::format::{format_lqp, TypeFormatter};
use nql::plan::node::{NodeId, NodeKind, Plan};
use nql::plan::slots::slots;
use nql::tooling::plan_graph;
use nql::types::alignments::{alignments_of, first_lists};
use nql::types::cardinality::{Alignment, Minted, Origin};
use nql::types::ty::{cardinality_of, element_kind, relative_field_type};

/// Run every check on `built`, which was built from `source`.
pub fn check_plan(source: &str, built: &Built) -> Result<(), String> {
    check_graph_matches_text_plan(built)?;
    let nodes = reachable(&built.plan, built.root);
    check_every_node_has_a_span_in_the_query(source, built, &nodes)?;
    check_every_minted_alignment_is_introduced_by_exactly_one_node(source, &built.plan, &nodes)
}

/// Node %N of the graph is line %N of `format_lqp`: same kind, same type,
/// and its edges come from the line's references in order.
fn check_graph_matches_text_plan(built: &Built) -> Result<(), String> {
    let mut graph_formatter = TypeFormatter::new();
    let graph = plan_graph(
        &built.plan,
        built.root,
        |n| built.source_span(n),
        &mut graph_formatter,
    );
    let text = format_lqp(&built.plan, built.root, &mut TypeFormatter::new());
    let lines: Vec<&str> = text.lines().collect();
    let nodes = graph["nodes"].as_array().expect("nodes");
    let edges = graph["edges"].as_array().expect("edges");
    let ids: Vec<u64> = nodes
        .iter()
        .map(|n| n["id"].as_u64().expect("id"))
        .collect();
    if ids != (0..lines.len() as u64).collect::<Vec<_>>() {
        return Err("the graph's node ids are not the text plan's line numbers".to_string());
    }
    if graph["root"].as_u64() != Some(lines.len() as u64 - 1) {
        return Err("the graph's root is not the text plan's last line".to_string());
    }
    for (node, line) in nodes.iter().zip(&lines) {
        let id = node["id"].as_u64().expect("id");
        let (head, type_text) = line.rsplit_once(" : ").expect("a line has a type");
        let (_, expression) = head.split_once(" = ").expect("a line has an expression");
        let mut kind = expression.split(' ').next().expect("a kind");
        // The text spells a `cast_if` cast `cast?`; the graph says `cast` with
        // `cast_if`.
        if kind == "cast?" {
            if node["cast_if"].as_bool() != Some(true) {
                return Err(format!("graph node {id} is a `cast?` without cast_if"));
            }
            kind = "cast";
        } else if kind == "cast" && node["cast_if"].as_bool() != Some(false) {
            return Err(format!("graph node {id} is a `cast` with cast_if"));
        }
        if node["kind"].as_str() != Some(kind) || node["type"].as_str() != Some(type_text) {
            return Err(format!(
                "graph node {id} is {} : {} but the text plan says {kind} : {type_text}",
                node["kind"], node["type"]
            ));
        }
        let alignments = if type_text.ends_with(')') {
            type_text.rsplit_once(" @ ").expect("a cardinality").1
        } else {
            "()"
        };
        let names: Vec<String> = uppercase_runs(alignments);
        let node_names: Vec<String> = node["alignments"]
            .as_array()
            .expect("alignments")
            .iter()
            .map(|n| n.as_str().expect("a name").to_string())
            .collect();
        if node_names != names {
            return Err(format!(
                "graph node {id} has alignments {node_names:?}, the text plan {names:?}"
            ));
        }
        let sources: Vec<u64> = edges
            .iter()
            .filter(|edge| edge["target"].as_u64() == Some(id))
            .map(|edge| edge["source"].as_u64().expect("source"))
            .collect();
        let expected: Vec<u64> = if kind == "literal" || kind == "scan" {
            Vec::new()
        } else {
            references(expression)
        };
        if sources != expected {
            return Err(format!(
                "graph node {id} reads {sources:?}, the text plan {expected:?}"
            ));
        }
    }
    Ok(())
}

/// Python's `re.findall(r"[A-Z]+", text)`.
fn uppercase_runs(text: &str) -> Vec<String> {
    let mut runs = Vec::new();
    let mut current = String::new();
    for c in text.chars() {
        if c.is_ascii_uppercase() {
            current.push(c);
        } else if !current.is_empty() {
            runs.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        runs.push(current);
    }
    runs
}

/// Python's `[int(ref) for ref in re.findall(r"%(\d+)", text)]`.
fn references(text: &str) -> Vec<u64> {
    let mut refs = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find('%') {
        rest = &rest[at + 1..];
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !digits.is_empty() {
            refs.push(digits.parse().expect("digits"));
        }
    }
    refs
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
    // A conversion of structs to a common type gives the lists inside them
    // that type's alignments, which both sides of `??` then share.
    for node in nodes {
        if matches!(
            plan.kind(*node),
            NodeKind::Cast {
                conversion: None,
                ..
            }
        ) {
            for alignment in alignments_of(plan.ty(*node)) {
                minters.entry(alignment).or_insert(*node);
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
    let output_cardinality = cardinality_of(output_type);
    match plan.kind(id) {
        NodeKind::Filter { predicate, .. } => {
            // The filtered axis is the predicate's last.
            let filtered = cardinality_of(plan.ty(*predicate)).len() - 1;
            vec![(output_cardinality[filtered].alignment.clone(), Minted::Rows)]
        }
        NodeKind::Flatten { .. } => {
            let last = output_cardinality.last().expect("a flatten is a list");
            vec![(last.alignment.clone(), Minted::Rows)]
        }
        NodeKind::ListLiteral { depth, .. } => {
            // Every axis past the context, those inside struct fields included.
            let past_context = relative_field_type(output_type, &output_cardinality[..*depth]);
            alignments_of(&past_context)
                .into_iter()
                .map(|alignment| (alignment, Minted::Literal))
                .collect()
        }
        // A step's elements and an object's entries: the last axis; a cast
        // from `dynamic`: the lists its operand does not have.
        NodeKind::Dynamic(DynamicNode::Elements { .. } | DynamicNode::Entries { .. }) => {
            let last = output_cardinality.last().expect("elements are a list");
            vec![(last.alignment.clone(), Minted::Dynamic)]
        }
        NodeKind::Dynamic(DynamicNode::Cast { operand, .. }) => {
            let had = alignments_of(plan.ty(*operand));
            alignments_of(output_type)
                .into_iter()
                .filter(|alignment| !had.contains(alignment))
                .map(|alignment| (alignment, Minted::Dynamic))
                .collect()
        }
        NodeKind::GroupBy { .. } => {
            let group_struct = element_kind(output_type)
                .as_struct()
                .expect("a group's element is a struct");
            let value_type = &group_struct.get_field("value").ty;
            let groups = output_cardinality.last().expect("a group is a list");
            vec![
                (groups.alignment.clone(), Minted::Groups),
                (
                    cardinality_of(value_type)[0].alignment.clone(),
                    Minted::Value,
                ),
            ]
        }
        NodeKind::Aggregate { .. } => {
            // The first list on each path into its result, each alignment once.
            let depth = plan.context_depth(id);
            let output_per_row = relative_field_type(output_type, &output_cardinality[..depth]);
            let mut picked: Vec<Alignment> = Vec::new();
            for first in first_lists(&output_per_row) {
                let alignment = cardinality_of(&first)[0].alignment.clone();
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
