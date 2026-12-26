//! A node that reads a source: a `Scan`, or the link of one struct to a table
//! of its database, which also is a null or an error where that struct is.

use super::{diff, way, At, Look, Rule, SourceId, Updated, When};
use crate::change::{Change, Held};
use crate::maintain::motion::Motion;
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::types::ty::list_depth;

pub(super) struct Source {
    source: SourceId,
    sources: [SourceId; 1],
    /// A link's struct.
    inputs: Vec<NodeId>,
}

impl Source {
    pub fn new(plan: &Plan, node: NodeId, source: SourceId) -> Source {
        let inputs = match plan.kind(node) {
            NodeKind::Link { producer, .. } => {
                debug_assert_eq!(list_depth(plan.ty(*producer)), 0);
                vec![*producer]
            }
            _ => Vec::new(),
        };
        Source {
            source,
            sources: [source],
            inputs,
        }
    }
}

impl Rule for Source {
    fn needs(&self, inputs: &[&Motion], needed: bool) -> Vec<bool> {
        vec![needed; inputs.len()]
    }

    fn depth(&self) -> usize {
        0
    }

    fn inputs(&self) -> &[NodeId] {
        &self.inputs
    }

    fn sources(&self) -> &[SourceId] {
        &self.sources
    }

    fn source(&self) -> Option<SourceId> {
        Some(self.source)
    }

    fn memoized(&self) -> bool {
        false
    }

    fn value(&self, at: At, look: &Look, when: When) -> Held {
        match look.combined_absence(&self.inputs, &way(at.row), when) {
            Some(value) => Held::Value(value),
            None => look.source(self.source, when).clone(),
        }
    }

    fn update(&self, at: At, changes: &[Option<&Change>], look: &Look) -> Updated {
        if changes.iter().any(Option::is_some) {
            let before = look.row(self, at, When::Before);
            return Updated::Change(diff(&before, &look.row(self, at, When::After)));
        }
        Updated::Change(look.source_change(self.source).cloned())
    }
}
