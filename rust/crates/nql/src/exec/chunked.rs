//! A filter of a match, run a bounded number of pairs of rows at a time.
//!
//! The match and what the predicate computes of its rows are not evaluated for
//! all donor rows at once: with few keys they are the donor rows times the
//! target's. The filter takes them a run of donor rows at a time and keeps
//! what passes.

use super::{matching, Executor};
use crate::error::ExecutionError;
use crate::plan::node::{MatchRows, NodeId, NodeKind, Plan};
use crate::plan::slots::slots;
use crate::types::value::Value;

/// The pairs of rows a run has, or a few more: a donor row is not split.
const PAIRS: usize = 100_000;

/// The nodes a filter of the match `matched` computes from its rows, in order,
/// the match first, and the filter; None where something else reads one of
/// them, or one is not computed row by row.
pub(super) fn fused(plan: &Plan, matched: NodeId) -> Option<(Vec<NodeId>, NodeId)> {
    let NodeKind::Match {
        zip_depth: 0,
        depth: 1,
        rows: MatchRows::All | MatchRows::Linked(_),
        ..
    } = plan.kind(matched)
    else {
        return None;
    };

    // Ids are made after those they read, so one pass finds all that read.
    let mut cone = vec![matched];
    let mut filter = None;
    for id in (matched.0 + 1..plan.len() as u32).map(NodeId) {
        let slots = slots(plan.kind(id));
        let read = slots.iter().filter(|s| cone.contains(&s.child)).count();
        if read == 0 {
            continue;
        }
        let all = read == slots.len();
        match plan.kind(id) {
            NodeKind::Filter { input, predicate }
                if *input == matched && cone.contains(predicate) =>
            {
                filter.replace(id).is_none().then_some(())?;
            }
            NodeKind::Lift {
                producer,
                donor,
                zip_depth: 0,
                depth: 1,
            } if cone.contains(donor) => {
                (!cone.contains(producer)).then_some(())?;
                cone.push(id);
            }
            NodeKind::FieldAccess { .. }
            | NodeKind::Function { .. }
            | NodeKind::Coalesce { .. }
            | NodeKind::HasValue { .. }
            | NodeKind::Cast { .. }
                if all =>
            {
                cone.push(id)
            }
            _ => return None,
        }
    }
    // Each is read by another of them or the filter: none is the result.
    let filter = filter?;
    let taken = cone.iter().chain([&filter]);
    let read: Vec<NodeId> = taken
        .flat_map(|&node| slots(plan.kind(node)))
        .map(|slot| slot.child)
        .collect();
    cone.iter()
        .all(|node| read.contains(node))
        .then_some((cone, filter))
}

/// Whether the node is a match that a filter takes in runs, or is computed
/// from the rows of one.
pub(super) fn left_out(plan: &Plan, node: NodeId) -> bool {
    match plan.kind(node) {
        NodeKind::Match { .. } => fused(plan, node).is_some(),
        NodeKind::Lift { donor, .. } => left_out(plan, *donor),
        NodeKind::FieldAccess { .. }
        | NodeKind::Function { .. }
        | NodeKind::Coalesce { .. }
        | NodeKind::HasValue { .. }
        | NodeKind::Cast { .. } => {
            let slots = slots(plan.kind(node));
            !slots.is_empty() && slots.iter().all(|slot| left_out(plan, slot.child))
        }
        _ => false,
    }
}

impl Executor<'_> {
    /// The value of `filter`, whose input match was left out.
    pub(super) fn filter_in_runs(
        &self,
        plan: &Plan,
        matched: NodeId,
        values: &[Option<Value>],
    ) -> Result<Value, ExecutionError> {
        let (cone, filter) = fused(plan, matched).expect("a match that was left out");
        let NodeKind::Match {
            target,
            donor,
            on,
            within,
            ..
        } = plan.kind(matched)
        else {
            unreachable!("only a match is left out");
        };

        // What is read per donor row: the match's own, and what is lifted.
        let mut sliced = vec![*donor];
        sliced.extend(on.iter().map(|&(_, donor)| donor));
        let bounds = within.iter().flat_map(|w| &w.bounds);
        sliced.extend(bounds.map(|&(_, bound)| bound));
        for &node in &cone {
            if let NodeKind::Lift { producer, .. } = plan.kind(node) {
                sliced.push(*producer);
            }
        }
        sliced.sort_unstable();
        sliced.dedup();

        let mut own: Vec<Option<Value>> = vec![None; plan.len()];
        let mut whole: Vec<NodeId> = vec![*target];
        whole.extend(on.iter().map(|&(target, _)| target));
        whole.extend(within.iter().map(|w| w.target));
        for &node in &whole {
            own[node.index()].clone_from(&values[node.index()]);
        }

        // A donor that is no list, or a target, gives no rows to run over.
        let rows = |node: NodeId| match &values[node.index()] {
            Some(Value::List(rows)) => Some(rows),
            _ => None,
        };
        let (donors, targets) = (rows(*donor), rows(*target));
        let run = match (donors, targets) {
            (Some(_), Some(targets)) => {
                let keys: Vec<&Value> = on
                    .iter()
                    .map(|&(key, _)| values[key.index()].as_ref().expect("a key"))
                    .collect();
                let donor_keys: Vec<&Value> = on
                    .iter()
                    .map(|&(_, key)| values[key.index()].as_ref().expect("a key"))
                    .collect();
                let floats = matching::as_floats(plan, on);
                matching::counts(targets.len(), &keys, &donor_keys, &floats)
            }
            _ => None,
        };
        let length = donors.map_or(0, |donors| donors.len());
        let mut kept = Vec::with_capacity(length);
        let mut from = 0;
        loop {
            let to = match &run {
                Some(counts) => {
                    let mut pairs = 0;
                    let mut to = from;
                    while to < length && (to == from || pairs + counts[to] <= PAIRS) {
                        pairs += counts[to];
                        to += 1;
                    }
                    to
                }
                None => length,
            };
            for &node in &sliced {
                let value = values[node.index()]
                    .as_ref()
                    .expect("a value per donor row");
                own[node.index()] = Some(match (value, &run) {
                    (Value::List(rows), Some(_)) => Value::List(rows[from..to].to_vec()),
                    (value, _) => value.clone(),
                });
            }
            // Lifted values of no donor row are as they are.
            for &node in &cone {
                own[node.index()] = Some(self.eval(plan, node, &own)?);
            }
            let found = self.eval(plan, filter, &own)?;
            match (found, &run) {
                (Value::List(rows), Some(_)) => kept.extend(rows),
                (found, _) => return Ok(found),
            }
            from = to;
            if from >= length {
                return Ok(Value::List(kept));
            }
        }
    }
}
