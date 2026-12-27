//! What a view does with what comes: what it gives, what it keeps and how
//! that grows, what it computes again, and what it needs of each source. By
//! the plan's nodes; `session` says it in the query's words.

use super::motion::Motion;
use super::rules::Keeping;
use super::view::View;
use crate::plan::node::{NodeId, NodeKind};
use crate::plan::ops::Operation;
use crate::types::element::Kind;
use crate::types::ty::list_depth;

/// What the changes of the result are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gives {
    /// Rows that only come, and never change or go.
    RowsCome,
    /// Rows that come, change and go.
    RowsChange,
    /// One value that changes.
    Value,
}

/// How the memory of something kept grows, the least first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Growth {
    /// Not with what comes; to at most this many entries, where the query says.
    Bounded(Option<usize>),
    /// With the number of different values the node gives: a group's keys, or
    /// what `distinct` is given.
    Values(NodeId),
    Input,
}

impl Growth {
    fn worst(self, other: Growth) -> Growth {
        let rank = |growth: &Growth| match growth {
            Growth::Bounded(_) => 0,
            Growth::Values(_) => 1,
            Growth::Input => 2,
        };
        match rank(&other) > rank(&self) {
            true => other,
            false => self,
        }
    }
}

/// One thing a view keeps.
#[derive(Clone, Debug)]
pub struct Holds {
    /// The node that keeps it.
    pub node: NodeId,
    pub what: &'static str,
    pub growth: Growth,
}

/// What a view does, by its plan's nodes.
#[derive(Clone, Debug)]
pub struct Explained {
    pub gives: Gives,
    pub keeps: Vec<Holds>,
    /// The nodes that are computed again from the whole of a list when
    /// something in it changes.
    pub again: Vec<NodeId>,
    /// Each source's name, whether it changes, and whether its rows are kept.
    pub sources: Vec<(String, bool, bool)>,
}

impl View {
    pub fn explain(&self) -> Explained {
        let motion = &self.motions[self.root.index()];
        let list = matches!(self.plan.ty(self.root).kind, Kind::List(_));
        let gives = match (list, motion.only_come()) {
            (true, true) => Gives::RowsCome,
            (true, false) => Gives::RowsChange,
            (false, _) => Gives::Value,
        };
        let mut keeps = Vec::new();
        let mut again = Vec::new();
        for &node in &self.order {
            let rule = self.rules.get(node);
            let inputs = rule.inputs().iter();
            let inputs: Vec<&Motion> = inputs.map(|i| &self.motions[i.index()]).collect();
            if rule.computes_again(&inputs) {
                again.push(node);
            }
            if let Some((what, keeping)) = rule.keeping() {
                let growth = self.growth(node, keeping);
                keeps.push(Holds { node, what, growth });
            }
        }
        let sources = self.source_states().collect();
        Explained {
            gives,
            keeps,
            again,
            sources,
        }
    }

    /// The node of the plan given that `node` of the view's stands for.
    pub(crate) fn origin(&self, node: NodeId) -> NodeId {
        self.from[node.index()]
    }

    /// The node to name a key by: of a key of one field, that field's value.
    pub(crate) fn shown_key(&self, node: NodeId) -> NodeId {
        match self.plan.kind(node) {
            NodeKind::Struct { fields } if fields.len() == 1 => fields[0].1,
            _ => node,
        }
    }

    /// How what `node` keeps grows.
    fn growth(&self, node: NodeId, keeping: Keeping) -> Growth {
        let rule = self.rules.get(node);
        let depth = rule.depth();
        let input = rule.inputs().first().copied();
        // How many rows of K there are.
        let rows = |input: NodeId| {
            (0..depth).fold(Growth::Bounded(None), |all, level| {
                all.worst(self.elements(input, level))
            })
        };
        let Some(input) = input else {
            return Growth::Input;
        };
        match keeping {
            Keeping::One => match depth {
                0 => Growth::Bounded(Some(1)),
                _ => rows(input),
            },
            Keeping::AtMost(n) => match depth {
                0 => Growth::Bounded(Some(n)),
                _ => rows(input),
            },
            Keeping::Each(of) => rows(input).worst(Growth::Values(of)),
            Keeping::Elements => {
                let own = rows(input).worst(self.elements(input, depth));
                // A match keeps the rows it looks in as well.
                match self.plan.kind(node) {
                    NodeKind::Match {
                        target, zip_depth, ..
                    } => own.worst(self.elements(*target, *zip_depth)),
                    _ => own,
                }
            }
        }
    }

    /// How the number of elements of the lists `level` axes into the value of
    /// `node` grows.
    fn elements(&self, node: NodeId, level: usize) -> Growth {
        if !self.motions[node.index()].stirs(0) {
            return Growth::Bounded(None);
        }
        let depth = |node: NodeId| list_depth(self.plan.ty(node));
        match self.plan.kind(node) {
            NodeKind::Literal { .. } => Growth::Bounded(None),
            NodeKind::GroupBy { input, key } => match level + 1 {
                axes if axes == depth(node) => Growth::Values(*key),
                axes if axes < depth(node) => self.elements(*input, level),
                _ => Growth::Input,
            },
            NodeKind::Apply {
                operation: Operation::Distinct | Operation::Union { all: false },
                arguments,
                depth: context,
            } if level == *context => Growth::Values(arguments[0]),
            NodeKind::Apply {
                operation: Operation::Slice { .. },
                arguments,
                depth: context,
            } if level == *context => match self.rules.get(node).window() {
                Some(n) => Growth::Bounded(Some(n)),
                None => self.elements(arguments[0], level),
            },
            NodeKind::FieldAccess { producer, .. } if level < depth(*producer) => {
                self.elements(*producer, level)
            }
            NodeKind::Lift {
                producer,
                donor,
                zip_depth,
                depth: lifted,
            } => match level {
                _ if level < *zip_depth => self.elements(*producer, level),
                _ if level < *lifted => self.elements(*donor, level),
                _ => self.elements(*producer, level - lifted + zip_depth),
            },
            NodeKind::Projection { input, .. } if level < depth(*input) => {
                self.elements(*input, level)
            }
            _ => match self.rules.get(node).inputs().first() {
                Some(&input) if level < depth(input) => self.elements(input, level),
                _ => Growth::Input,
            },
        }
    }
}
