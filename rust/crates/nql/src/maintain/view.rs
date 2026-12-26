//! `View`: a query kept current.

use std::collections::BTreeSet;

use super::errors::Errors;
use super::lookup::{way, Look};
use super::rules::{rule_for, Reads, Rules};
use super::save::Told;
use super::sources::{self, SourceChange, SourceId, SourceInfo, SourceState, Sources};
use super::tables::When;
use super::walk::{Touched, Walk};
use crate::change::{Change, Held};
use crate::error::ExecutionError;
use crate::exec::recurse::placeholders;
use crate::optimize::{lifted_out, links_as_matches, matches};
use crate::plan::catalog::SchemaCatalog;
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::plan::slots::{post_order, slots};

/// The nodes of `order` that the rules read, from the root down: a rule may
/// compute what a node below it does, which then needs no keeping current.
fn read_by_rules(order: &[NodeId], root: NodeId, rules: &Rules) -> Vec<NodeId> {
    let mut read = BTreeSet::from([root]);
    for &node in order.iter().rev() {
        if !read.contains(&node) {
            continue;
        }
        let rule = rules.get(node);
        read.extend(rule.inputs());
        if let Some((_, outer)) = rule.outer() {
            read.extend(outer);
        }
    }
    order.iter().copied().filter(|n| read.contains(n)).collect()
}

/// The plan a view runs: the rewrites, in one place.
fn rewritten(plan: &Plan, root: NodeId, rewrites: bool) -> (Plan, NodeId) {
    let (mut plan, mut root) = (plan.clone(), root);
    if rewrites {
        let out = lifted_out(&plan, root);
        (plan, root) = (out.plan, out.root);
    }
    // A relational link is kept as a match of its target's rows.
    let linked = links_as_matches(&plan, root);
    (plan, root) = (linked.plan, linked.root);
    if rewrites {
        let matched = matches(&plan, root);
        (plan, root) = (matched.plan, matched.root);
    }
    (plan, root)
}

/// What a step did.
#[derive(Clone, Debug)]
pub struct StepResult {
    /// The change of the result since the last one that was given; None where
    /// there is none, or where the result is an error.
    pub change: Option<Change>,
    /// The result holds an error value: what one of them says. The step took
    /// effect; the next good one gives the change from what was given before.
    pub error: Option<ExecutionError>,
}

/// A query kept current.
pub struct View {
    pub(super) plan: Plan,
    pub(super) root: NodeId,
    pub(super) catalog: SchemaCatalog,
    /// The nodes that have rules, in id order.
    pub(super) order: Vec<NodeId>,
    pub(super) rules: Rules,
    pub(super) sources: Vec<SourceState>,
    /// Each node's change in the last step; after the first, only the root's.
    pub(super) changes: Vec<Option<Change>>,
    pub(super) steps: u64,
    pub(super) errors: Errors,
    /// The result's change since the last one given, while it is an error.
    pub(super) pending: Option<Change>,
    /// What of those was last saved.
    pub(super) told: Told,
    /// A read that failed, which ends the view.
    failed: Option<ExecutionError>,
}

impl View {
    /// A view of the plan `root`, as built and not pushed down, over the
    /// sources of `catalog`. Work that repeats over rows it does not depend on
    /// is computed once, and filters by equality over a repeated list become
    /// matches.
    pub fn new(plan: &Plan, root: NodeId, catalog: &SchemaCatalog) -> Result<View, ExecutionError> {
        let (plan, root) = rewritten(plan, root, true);
        View::of(plan, root, catalog)
    }

    /// `new` without those two rewrites, for tests: only the links are read as
    /// matches, which keeping a query current needs.
    #[doc(hidden)]
    pub fn as_built(
        plan: &Plan,
        root: NodeId,
        catalog: &SchemaCatalog,
    ) -> Result<View, ExecutionError> {
        let (plan, root) = rewritten(plan, root, false);
        View::of(plan, root, catalog)
    }

    fn of(plan: Plan, root: NodeId, catalog: &SchemaCatalog) -> Result<View, ExecutionError> {
        let mut reachable = post_order(&plan, root);
        reachable.sort_unstable();
        let needed = placeholders(&plan, &reachable);
        let bound = |node: &NodeId| needed.get(node).is_some_and(|n| !n.is_empty());

        // The sources, one per table or reader, and what reads them.
        let mut sources = Sources::default();
        let mut reads = Reads::default();
        for &node in &reachable {
            match plan.kind(node) {
                NodeKind::Scan { key, request } => {
                    if !request.is_empty() {
                        return Err(ExecutionError(
                            "a view is made from a plan that is not pushed down".to_string(),
                        ));
                    }
                    let source = catalog.get_source(key).expect("a source of the catalog");
                    let id = sources.register(key, &source.ty, &source.reader);
                    reads.sources.insert(node, id);
                }
                NodeKind::Target { link } => {
                    let id = sources.register(&link.name, plan.ty(node), &link.reader);
                    reads.sources.insert(node, id);
                }
                NodeKind::Link { link, .. } if link.to.is_empty() && link.on.is_empty() => {
                    let id = sources.register(&link.name, &link.ty, &link.reader);
                    reads.sources.insert(node, id);
                }
                _ => {}
            }
        }

        // What each `recurse` reads: its own inputs and its body's.
        for &node in &reachable {
            let NodeKind::Recurse {
                start,
                step,
                key,
                max_depth,
                ..
            } = *plan.kind(node)
            else {
                continue;
            };
            let mut read = vec![start];
            read.extend(max_depth);
            let mut others = Vec::new();
            for body in [Some(step), key].into_iter().flatten() {
                if !bound(&body) {
                    read.push(body);
                }
                for inner in post_order(&plan, body) {
                    if !bound(&inner) {
                        continue;
                    }
                    let children = slots(plan.kind(inner)).into_iter().map(|s| s.child);
                    read.extend(children.filter(|child| !bound(child)));
                    others.extend(reads.others.get(&inner).into_iter().flatten());
                    others.extend(reads.sources.get(&inner));
                }
            }
            reads.bodies.insert(node, read);
            reads.others.insert(node, others);
        }

        // A rule for each node that has a value between steps.
        let order: Vec<NodeId> = reachable.iter().copied().filter(|n| !bound(n)).collect();
        let mut rules = Rules((0..plan.len()).map(|_| None).collect());
        for &node in &order {
            rules.0[node.index()] = Some(rule_for(&plan, node, &reads));
        }
        let order = read_by_rules(&order, root, &rules);

        Ok(View {
            changes: vec![None; plan.len()],
            plan,
            root,
            catalog: catalog.clone(),
            order,
            rules,
            sources: sources.0,
            steps: 0,
            errors: Errors::default(),
            pending: None,
            told: Told::default(),
            failed: None,
        })
    }

    pub fn sources(&self) -> impl Iterator<Item = SourceInfo<'_>> {
        let sources = self.sources.iter().enumerate();
        sources.map(|(index, state)| state.info(SourceId(index)))
    }

    /// The change of the result that these changes of the sources make. The
    /// first step inserts the values as they are at the start. An error ends
    /// the view: a read that failed, or a change that does not apply.
    pub fn step(
        &mut self,
        changes: Vec<(SourceId, SourceChange)>,
    ) -> Result<StepResult, ExecutionError> {
        if let Some(error) = &self.failed {
            return Err(error.clone());
        }
        let result = self.run(changes);
        if let Err(error) = &result {
            self.failed = Some(error.clone());
        }
        result
    }

    /// The whole result now, computed by lookups.
    pub fn value(&self) -> Held {
        assert!(self.steps > 0, "a view has no value before its first step");
        let look = self.look();
        look.get(self.root, &way(&[]), When::After)
    }

    pub(super) fn look(&self) -> Look<'_> {
        Look::new(&self.plan, &self.catalog, &self.rules, &self.sources)
    }

    fn run(
        &mut self,
        changes: Vec<(SourceId, SourceChange)>,
    ) -> Result<StepResult, ExecutionError> {
        let first = self.steps == 0;
        sources::take(&mut self.sources, &self.catalog, changes, first)?;
        for &node in &self.order {
            self.rules.get(node).begin();
        }

        // Each node's change, its inputs' being made before it.
        let mut made: Vec<Option<Change>> = vec![None; self.plan.len()];
        let look = Look::new(&self.plan, &self.catalog, &self.rules, &self.sources);
        for &node in &self.order {
            let rule = self.rules.get(node);
            let outer = rule.outer().map_or(&[][..], |(_, outer)| outer);
            let all = rule
                .sources()
                .iter()
                .any(|source| self.sources[source.0].change.is_some());
            let walk = Walk {
                look: &look,
                node,
                rule,
                all,
            };
            let changes_of = |inputs: &[NodeId]| {
                let inputs = inputs.iter();
                let changes: Vec<Option<&Change>> =
                    inputs.map(|input| made[input.index()].as_ref()).collect();
                changes
            };
            made[node.index()] = if first {
                // Rows are kept where a rule needs it, and the result is given
                // whole.
                rule.prepare(&look, None);
                walk.keep(&mut Vec::new());
                (node == self.root).then(|| Change::Set(look.get(node, &[], When::After)))
            } else {
                let (inputs, outer) = (changes_of(rule.inputs()), changes_of(outer));
                rule.prepare(&look, Some(&inputs));
                walk.walk(&mut Vec::new(), &inputs, &outer, &Touched::default())
            };
        }
        if let Some(error) = look.failure.borrow_mut().take() {
            return Err(error);
        }
        drop(look);
        self.changes = made;
        self.steps += 1;

        // Where the result holds an error, its change waits.
        let change = self.changes[self.root.index()].clone();
        if let Some(change) = &change {
            self.errors.apply(change);
        }
        let change = match (self.pending.take(), change) {
            (Some(before), Some(change)) => before.then(change),
            (before, change) => before.or(change),
        };
        Ok(match self.errors.first() {
            Some(message) => {
                self.pending = change;
                StepResult {
                    change: None,
                    error: Some(ExecutionError(message.to_string())),
                }
            }
            None => StepResult {
                change,
                error: None,
            },
        })
    }
}
