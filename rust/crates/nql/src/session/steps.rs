//! A plan in short: each read with what it asks of its source, and the work
//! that is left to do in memory, in the order it is done.

use std::collections::HashMap;

use crate::package::Request;
use crate::plan::catalog::SchemaCatalog;
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::plan::ops::Operation;
use crate::plan::slots::{post_order, slots};
use crate::syntax::span::Span;
use crate::types::element::Kind;
use crate::types::ty::element_of;

/// One line of a short plan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// A source or a link is read. `does` is the reader's description: the
    /// SQL, the file.
    Read {
        name: String,
        /// The records a link is read from.
        of: Option<String>,
        does: String,
    },
    /// Rows are matched by keys in memory: whose rows, and where the query
    /// asks for each equality.
    Match { of: String, on: Vec<Option<Span>> },
    /// Work in memory: what, and where the query asks for it.
    Memory {
        verb: &'static str,
        span: Option<Span>,
    },
}

/// Whether `kind` computes a value from values, row by row.
fn computes(kind: &NodeKind) -> bool {
    matches!(
        kind,
        NodeKind::Function { .. }
            | NodeKind::Cast { .. }
            | NodeKind::Coalesce { .. }
            | NodeKind::HasValue { .. }
    )
}

pub(super) fn steps(
    plan: &Plan,
    root: NodeId,
    catalog: &SchemaCatalog,
    span: impl Fn(NodeId) -> Option<Span>,
    equalities: impl Fn(NodeId) -> Vec<NodeId>,
) -> Vec<Step> {
    let mut nodes = post_order(plan, root);
    nodes.sort_unstable();
    // The nodes whose value is part of a larger expression, or of a test.
    let mut inner: HashMap<NodeId, bool> = HashMap::new();
    for &id in nodes.iter().rev() {
        let kind = plan.kind(id);
        let passes = matches!(kind, NodeKind::Lift { .. }) && inner.contains_key(&id);
        for (index, slot) in slots(kind).iter().enumerate() {
            let tested = matches!(kind, NodeKind::Filter { .. }) && index == 1;
            // The first two slots of a match are its rows; the others keys.
            let key = matches!(kind, NodeKind::Match { .. }) && index >= 2;
            if computes(kind) || tested || passes || key {
                inner.insert(slot.child, true);
            }
        }
    }
    let mut steps = Vec::new();
    for id in nodes {
        let kind = plan.kind(id);
        let memory = |verb, node: NodeId| Step::Memory {
            verb,
            span: span(node),
        };
        match kind {
            NodeKind::Scan { key, request } => {
                let Some(source) = catalog.get_source(key) else {
                    continue;
                };
                steps.push(Step::Read {
                    name: key.clone(),
                    of: None,
                    does: source.reader.describe(request),
                });
            }
            NodeKind::Link {
                producer,
                link,
                request,
            } => {
                let record = match &element_of(plan.ty(*producer)).kind {
                    Kind::Struct(record) => record.name.as_deref().map(str::to_string),
                    _ => None,
                };
                let request = Request {
                    by: link.to.clone(),
                    ..request.clone()
                };
                steps.push(Step::Read {
                    name: link.name.clone(),
                    of: record,
                    does: link.reader.describe(&request),
                });
            }
            NodeKind::Filter { predicate, .. } => steps.push(memory("filter", *predicate)),
            NodeKind::Match { target, .. } => steps.push(Step::Match {
                of: rows_name(plan, *target),
                on: equalities(id).into_iter().map(&span).collect(),
            }),
            NodeKind::GroupBy { key, .. } => steps.push(memory("group by", *key)),
            NodeKind::Aggregate { .. } => steps.push(memory("aggregate", id)),
            NodeKind::Flatten { .. } => steps.push(memory("flatten", id)),
            NodeKind::Recurse { .. } => steps.push(memory("recurse", id)),
            NodeKind::Apply { operation, .. } => {
                // `xs[0]` that a reader skips to is still an index to its writer.
                let verb = match operation {
                    Operation::First => "index",
                    operation => operation.name(),
                };
                steps.push(memory(verb, id))
            }
            kind if computes(kind) && !inner.contains_key(&id) => steps.push(memory("compute", id)),
            _ => {}
        }
    }
    steps
}

/// What the rows `node` gives are called: the source or link they are of.
fn rows_name(plan: &Plan, node: NodeId) -> String {
    match plan.kind(node) {
        NodeKind::Scan { key, .. } => key.clone(),
        NodeKind::Link { link, .. } | NodeKind::Target { link } => link.name.clone(),
        NodeKind::FieldAccess { field_name, .. } => field_name.clone(),
        NodeKind::Filter { input, .. } => rows_name(plan, *input),
        NodeKind::Lift { producer, .. } => rows_name(plan, *producer),
        NodeKind::Match { target, .. } => rows_name(plan, *target),
        _ => "rows".to_string(),
    }
}
