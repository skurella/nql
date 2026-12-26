//! Where a run's error came from. An error value is passed along as it is, so
//! the first node, children before parents, whose value holds the very error
//! that was raised is the one that made it. This costs nothing until a run
//! fails.

use std::sync::Arc;

use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::types::value::Value;

/// The node that made an error, and the index in its outermost list of the
/// row it made it in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Origin {
    pub node: NodeId,
    pub row: Option<usize>,
}

fn holds(value: &Value, message: &Arc<str>) -> bool {
    match value {
        Value::Error(found) => Arc::ptr_eq(found, message),
        Value::Struct(items) | Value::List(items) => items.iter().any(|v| holds(v, message)),
        _ => false,
    }
}

/// The origin of `message` among `nodes`, in order, whose values `values`
/// holds; `made_by_links` says whether a link's own node made it. An error
/// that a reader gave has none.
pub(super) fn locate(
    plan: &Plan,
    nodes: impl IntoIterator<Item = NodeId>,
    values: &[Option<Value>],
    message: &Arc<str>,
    made_by_links: bool,
) -> Option<Origin> {
    let node = nodes.into_iter().find(|node| {
        values[node.index()]
            .as_ref()
            .is_some_and(|value| holds(value, message))
    })?;
    let reads = matches!(
        plan.kind(node),
        NodeKind::Scan { .. } | NodeKind::Link { .. } | NodeKind::Lookup(_)
    );
    if reads && !made_by_links {
        return None;
    }
    let row = match &values[node.index()] {
        Some(Value::List(rows)) => rows.iter().position(|row| holds(row, message)),
        _ => None,
    };
    Some(Origin { node, row })
}
