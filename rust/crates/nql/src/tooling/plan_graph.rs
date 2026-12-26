//! Describes an LQP as nodes and edges for the playground's plan graph
//! (Python's `tooling/plan_graph.py`).

use serde_json::{Map, Value as Json};

use crate::plan::dynamic::DynamicNode;
use crate::plan::format::TypeFormatter;
use crate::plan::node::{MatchRows, NodeId, NodeKind, Plan};
use crate::plan::slots::{post_order, slots, Slot};
use crate::syntax::span::Span;
use crate::tooling::schema_display::describe_type;
use crate::types::syntax::{cast_target_syntax, type_syntax};
use crate::types::ty::{cardinality_of, strip};
use crate::types::value::format_literal;

/// Describe the plan below `root` as JSON-ready nodes and
/// producer-to-consumer edges: `{root, nodes, edges}`.
///
/// Node ids, types and alignment names match `format_lqp`'s `%N` lines: the
/// same post-order walk, each shared node emitted once. `alignments` names
/// the output type's cardinality, outermost first; empty for a singleton.
/// A lift also carries its `zip_depth`, and a lift, a cast, a list_literal and
/// a projection their `depth`; a cast also carries `cast_if`. `type_tree` is the output type as a
/// schema-style tree. With `source_span` (e.g. `Built::source_span`), nodes
/// carry the `span` of query text they came from. Pass the formatter given to
/// `format_lqp` to share its alignment names.
pub fn plan_graph(
    plan: &Plan,
    root: NodeId,
    source_span: impl Fn(NodeId) -> Option<Span>,
    type_formatter: &mut TypeFormatter,
) -> Json {
    let order = post_order(plan, root);
    let mut position = vec![usize::MAX; plan.len()];
    for (index, id) in order.iter().enumerate() {
        position[id.index()] = index;
    }
    let mut nodes: Vec<Json> = Vec::new();
    let mut edges: Vec<Json> = Vec::new();
    for (index, &id) in order.iter().enumerate() {
        let node = plan.node(id);
        // The node's kind, and the detail some kinds show beside it.
        let (kind, detail): (&str, Option<String>) = match &node.kind {
            NodeKind::Literal { value } => ("literal", Some(format_literal(value))),
            NodeKind::Scan { key, .. } => ("scan", Some(key.clone())),
            NodeKind::Link { link, .. } => ("link", Some(link.name.clone())),
            NodeKind::Lookup(lookup) => {
                let fields: Vec<&str> = lookup.keys.iter().map(|k| k.field.as_str()).collect();
                ("lookup", Some(fields.join(", ")))
            }
            NodeKind::Struct { .. } => ("struct", None),
            NodeKind::Projection { .. } => ("projection", None),
            NodeKind::ListLiteral { .. } => ("list_literal", None),
            NodeKind::FieldAccess { field_name, .. } => ("field_access", Some(field_name.clone())),
            NodeKind::Lift { .. } => ("lift", None),
            NodeKind::Filter { .. } => ("filter", None),
            NodeKind::Match { rows, .. } => match rows {
                MatchRows::All => ("match", None),
                MatchRows::Linked(link) | MatchRows::First(link) => {
                    ("match", Some(link.name.clone()))
                }
            },
            NodeKind::Target { link } => ("target", Some(link.name.clone())),
            NodeKind::GroupBy { .. } => ("group", None),
            NodeKind::Flatten { .. } => ("flatten", None),
            NodeKind::Function { signature, .. } => {
                ("function", Some(signature.function.name.clone()))
            }
            NodeKind::Aggregate { signature, .. } => {
                ("aggregate", Some(signature.declared_by.name().to_string()))
            }
            NodeKind::Cast { depth, .. } => {
                ("cast", Some(type_syntax(strip(&node.output_type, *depth))))
            }
            NodeKind::Coalesce { .. } => ("coalesce", None),
            NodeKind::HasValue { .. } => ("has_value", None),
            NodeKind::StructType { .. } => ("struct_type", None),
            NodeKind::Dynamic(dynamic) => match dynamic {
                DynamicNode::Field { field_name, .. } => {
                    ("dynamic_field", Some(field_name.clone()))
                }
                DynamicNode::Cast { depth, .. } => {
                    let target = cast_target_syntax(strip(&node.output_type, *depth));
                    ("cast", Some(target))
                }
                other => (other.name(), None),
            },
            NodeKind::Apply { operation, .. } => (operation.name(), None),
            NodeKind::Placeholder => ("placeholder", None),
            NodeKind::Recurse { .. } => ("recurse", None),
        };

        // The node, then an edge from each of its slots.
        let mut entry = Map::new();
        entry.insert("id".to_string(), Json::from(index));
        entry.insert("kind".to_string(), Json::from(kind));
        if let Some(detail) = detail {
            entry.insert("detail".to_string(), Json::from(detail));
        }
        match &node.kind {
            NodeKind::Lift {
                zip_depth, depth, ..
            }
            | NodeKind::Match {
                zip_depth, depth, ..
            } => {
                entry.insert("zip_depth".to_string(), Json::from(*zip_depth));
                entry.insert("depth".to_string(), Json::from(*depth));
            }
            NodeKind::Cast { cast_if, depth, .. }
            | NodeKind::Dynamic(DynamicNode::Cast { cast_if, depth, .. }) => {
                entry.insert("cast_if".to_string(), Json::Bool(*cast_if));
                entry.insert("depth".to_string(), Json::from(*depth));
            }
            NodeKind::ListLiteral { depth, .. } | NodeKind::Projection { depth, .. } => {
                entry.insert("depth".to_string(), Json::from(*depth));
            }
            _ => {}
        }
        entry.insert(
            "type".to_string(),
            Json::from(type_formatter.format(&node.output_type)),
        );
        entry.insert(
            "alignments".to_string(),
            Json::from(type_formatter.alignment_names(&cardinality_of(&node.output_type))),
        );
        // The same formatter names the tree's alignments, so they match the edges.
        entry.insert(
            "type_tree".to_string(),
            describe_type("", &node.output_type, type_formatter),
        );
        if let Some(span) = source_span(id) {
            let mut span_entry = Map::new();
            span_entry.insert("start".to_string(), Json::from(span.start));
            span_entry.insert("end".to_string(), Json::from(span.end));
            entry.insert("span".to_string(), Json::Object(span_entry));
        }
        nodes.push(Json::Object(entry));
        for slot in slots(&node.kind) {
            let mut edge = Map::new();
            edge.insert(
                "source".to_string(),
                Json::from(position[slot.child.index()]),
            );
            edge.insert("target".to_string(), Json::from(index));
            edge.insert("role".to_string(), Json::from(slot.role.clone()));
            if is_shape_slot(&node.kind, &slot) {
                edge.insert("shape".to_string(), Json::Bool(true));
            }
            edges.push(Json::Object(edge));
        }
    }
    let mut graph = Map::new();
    graph.insert("root".to_string(), Json::from(order.len() - 1));
    graph.insert("nodes".to_string(), Json::Array(nodes));
    graph.insert("edges".to_string(), Json::Array(edges));
    Json::Object(graph)
}

/// Whether `slot` gives the node its shape rather than data it computes
/// with: a projection's `input`, and the `donor` of a lift and a match
/// (docs/implementation/lqp.md).
fn is_shape_slot(kind: &NodeKind, slot: &Slot) -> bool {
    match kind {
        NodeKind::Projection { .. } => slot.attribute == "input",
        NodeKind::Lift { .. } | NodeKind::Match { .. } => slot.attribute == "donor",
        _ => false,
    }
}
