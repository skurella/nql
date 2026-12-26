//! Before a view's first step: what can happen to each node's value, from how
//! the sources change, and which nodes anything looks up, so that the rules
//! and the sources keep no more than that.

use std::sync::Arc;

use super::motion::{ListMotion, Motion};
use super::rules::{Reads, Rule, Rules};
use crate::package::{Names, Reader};
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::types::element::Kind;
use crate::types::ty::{list_depth, NqlType};

/// How the sources of a view change, where its caller says so and not their
/// readers' feeds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Moves {
    /// Rows of a list only come, each after those there are; nothing else
    /// changes.
    Grows,
    /// Rows of a list only come, anywhere; nothing else changes.
    Appends,
    Anything,
}

/// What can happen to a source's value.
pub(super) fn source_motion(
    ty: &NqlType,
    reader: &Arc<dyn Reader>,
    moves: Option<Moves>,
) -> Motion {
    let item = match &ty.kind {
        Kind::List(list) => Some(&list.item),
        _ => None,
    };
    let rows = |end, anywhere, go, element| {
        Motion::list(ListMotion {
            end,
            anywhere,
            go,
            moves: false,
            element: Box::new(element),
        })
    };
    let feed = match moves {
        Some(Moves::Anything) => return Motion::anything(ty),
        Some(only_come) => {
            let grows = only_come == Moves::Grows;
            return match item {
                Some(item) => rows(grows, !grows, false, Motion::still(item)),
                None => Motion::still(ty),
            };
        }
        None => reader.feed(),
    };
    let Some(feed) = feed else {
        return Motion::still(ty);
    };
    // A list that can be null can be replaced as a whole.
    let Some(item) = item.filter(|_| !ty.optional) else {
        return Motion::anything(ty);
    };
    match feed.names {
        _ if feed.grows => rows(true, false, false, Motion::still(item)),
        _ if feed.appends => rows(false, true, false, Motion::still(item)),
        Names::Fields(_) => rows(false, true, true, Motion::anything(item)),
        Names::Whole => rows(false, true, true, Motion::still(item)),
        Names::Given => Motion::anything(ty),
    }
}

/// The motion of each node, by its id. `sources` are the motions of the view's
/// sources.
pub(super) fn motions(
    plan: &Plan,
    order: &[NodeId],
    rules: &Rules,
    reads: &Reads,
    sources: &[Motion],
) -> Vec<Motion> {
    let mut motions: Vec<Motion> = plan
        .nodes
        .iter()
        .map(|node| Motion::still(&node.output_type))
        .collect();
    for &node in order {
        let rule = rules.get(node);
        let inputs: Vec<&Motion> = read_by(rule).map(|i| &motions[i.index()]).collect();
        let changes = inputs.iter().any(|input| input.changes());
        let ty = plan.ty(node);
        motions[node.index()] = match reads.sources.get(&node) {
            // A link's source also is what its struct is.
            Some(source) if changes => sources[source.0].or(&Motion::anything(ty)),
            Some(source) => sources[source.0].clone(),
            None => rule.motion(&inputs).unwrap_or_else(|| {
                let read = rule.sources();
                let read = read.iter().any(|source| sources[source.0].changes());
                Motion::shaped(ty, changes || read)
            }),
        };
    }
    motions
}

/// Which nodes are looked up, by id: the root where the `whole` value is
/// asked for, and what the rules read beyond the rows a step brings. Each rule
/// is told, and keeps accordingly.
pub(super) fn needs(
    plan: &Plan,
    order: &[NodeId],
    rules: &mut Rules,
    motions: &[Motion],
    root: NodeId,
    whole: bool,
    every_node: bool,
) -> Vec<bool> {
    let mut needed = vec![every_node; plan.len()];
    needed[root.index()] |= whole;

    // A node's consumers come after it, so it is settled when it is reached.
    for &node in order.iter().rev() {
        let Some(rule) = rules.get_mut(node) else {
            continue;
        };
        let inputs: Vec<NodeId> = read_by(rule.as_ref()).collect();
        let moving: Vec<&Motion> = inputs.iter().map(|i| &motions[i.index()]).collect();
        rule.settle(&moving, needed[node.index()]);
        if reads_group_key(plan, node) {
            continue;
        }
        let mut asked = rule.needs(&moving, needed[node.index()]);
        // What a rule says nothing of, as an outer input, is asked for.
        asked.resize(inputs.len(), true);
        // A replaced list above the rows is made again from all of its inputs.
        let depth = rule.depth();
        if moving.iter().any(|input| input.replaced_above(depth)) {
            asked = vec![true; inputs.len()];
        }
        for (input, asked) in inputs.iter().zip(asked) {
            needed[input.index()] |= asked;
        }
    }
    needed
}

/// The nodes a rule reads, the outer inputs after the others.
fn read_by<R: Rule + ?Sized>(rule: &R) -> impl Iterator<Item = NodeId> + '_ {
    let outer = rule.outer().map_or(&[][..], |(_, outer)| outer);
    rule.inputs().iter().chain(outer).copied()
}

/// A group lists its groups and has their keys whether or not it keeps their
/// members.
fn reads_group_key(plan: &Plan, node: NodeId) -> bool {
    let NodeKind::FieldAccess {
        producer,
        field_name,
    } = plan.kind(node)
    else {
        return false;
    };
    // Below another axis a group no one asks for drops its groups too.
    let of_group = matches!(plan.kind(*producer), NodeKind::GroupBy { .. });
    field_name == "key" && of_group && list_depth(plan.ty(*producer)) == 1
}
