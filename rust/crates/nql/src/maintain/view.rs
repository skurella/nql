//! `View`: a query kept current.

use std::collections::BTreeSet;

use super::analysis::{motions, needs, source_motion, Moves};
#[cfg(feature = "std")]
use super::closing::Closing;
use super::errors::Errors;
#[cfg(feature = "std")]
use super::finality::Until;
use super::lookup::{way, Look};
use super::motion::Motion;
use super::rules::{rule_for, Reads, Rules};
use super::save::Told;
use super::sources::{self, SourceChange, SourceId, SourceInfo, SourceState, Sources};
use super::tables::{path_key, Size, When};
use super::walk::{Touched, Walk};
use crate::change::{Change, Held, Key, Rows};
use crate::error::ExecutionError;
use crate::exec::recurse::placeholders;
use crate::optimize::{lifted_out, links_as_matches, matches, Rewritten};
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

/// The plan a view runs: the rewrites, in one place. With it, for each of its
/// nodes the node of the plan given that it stands for.
fn rewritten(plan: &Plan, root: NodeId, rewrites: bool) -> (Plan, NodeId, Vec<NodeId>) {
    let (mut plan, mut root) = (plan.clone(), root);
    let mut from: Vec<NodeId> = (0..plan.len()).map(|id| NodeId(id as u32)).collect();
    let mut apply = |next: Rewritten, plan: &mut Plan, root: &mut NodeId| {
        from = next.from.iter().map(|node| from[node.index()]).collect();
        (*plan, *root) = (next.plan, next.root);
    };
    if rewrites {
        let next = lifted_out(&plan, root);
        apply(next, &mut plan, &mut root);
    }
    // A relational link is kept as a match of its target's rows.
    let next = links_as_matches(&plan, root);
    apply(next, &mut plan, &mut root);
    if rewrites {
        let next = matches(&plan, root);
        apply(next, &mut plan, &mut root);
    }
    (plan, root, from)
}

/// What a view is asked for.
#[derive(Clone, Copy, Debug)]
pub struct ViewOptions {
    /// Whether [`View::value`] is asked, so that the whole result is kept.
    pub whole: bool,
    /// How every source changes, for a caller who brings their changes
    /// itself; None: as their readers' feeds say.
    pub moves: Option<Moves>,
    /// Every node is looked up, as the tests do, so that nothing is dropped.
    pub every_node: bool,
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
    /// The node of the plan given that each node of `plan` stands for.
    pub(super) from: Vec<NodeId>,
    pub(super) root: NodeId,
    pub(super) catalog: SchemaCatalog,
    /// The nodes that have rules, in id order.
    pub(super) order: Vec<NodeId>,
    pub(super) rules: Rules,
    pub(super) sources: Vec<SourceState>,
    /// Each node's change in the last step; after the first, only the root's.
    pub(super) changes: Vec<Option<Change>>,
    /// What can happen to each node's value.
    pub(super) motions: Vec<Motion>,
    pub(super) options: ViewOptions,
    /// The result's change is given though it holds errors, for a caller that
    /// judges each row.
    passes_errors: bool,
    /// Nodes whose changes are kept beside the root's.
    watched: Vec<NodeId>,
    pub(super) reads: Reads,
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
    pub fn new(
        plan: &Plan,
        root: NodeId,
        catalog: &SchemaCatalog,
        options: ViewOptions,
    ) -> Result<View, ExecutionError> {
        let (plan, root, from) = rewritten(plan, root, true);
        View::of((plan, root, from), catalog, options, &[], &[])
    }

    /// The view that gives final rows, as `until`, which a view of the same
    /// plan found, says they are.
    #[cfg(feature = "std")]
    pub fn closing(
        plan: &Plan,
        root: NodeId,
        catalog: &SchemaCatalog,
        until: Until,
    ) -> Result<Closing, ExecutionError> {
        let (plan, root, from) = rewritten(plan, root, true);
        let options = ViewOptions {
            whole: false,
            moves: None,
            every_node: false,
        };
        // Where the rows are groups of one source's, a group that closes is
        // forgotten, so that rows only come as before and totals are kept in
        // place of rows. Otherwise rows leave the view when nothing needs
        // them.
        let mut leaving = Vec::new();
        if !until.forgets() {
            leaving.push(until.anchor);
            leaving.extend(until.matched.iter().map(|m| m.source));
        }
        let watched: Vec<NodeId> = match (until.sessions, until.groups) {
            (Some(sessions), _) => vec![sessions.node, sessions.times],
            (None, groups) => groups.iter().map(|(group, ..)| *group).collect(),
        };
        let mut view = View::of((plan, root, from), catalog, options, &watched, &leaving)?;
        view.passes_errors = true;
        Ok(Closing::new(view, until))
    }

    /// `new` without those two rewrites, for tests: only the links are read as
    /// matches, which keeping a query current needs.
    #[doc(hidden)]
    pub fn as_built(
        plan: &Plan,
        root: NodeId,
        catalog: &SchemaCatalog,
        options: ViewOptions,
    ) -> Result<View, ExecutionError> {
        let (plan, root, from) = rewritten(plan, root, false);
        View::of((plan, root, from), catalog, options, &[], &[])
    }

    fn of(
        (plan, root, from): (Plan, NodeId, Vec<NodeId>),
        catalog: &SchemaCatalog,
        options: ViewOptions,
        watched: &[NodeId],
        leaving: &[SourceId],
    ) -> Result<View, ExecutionError> {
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

        // What can happen to each node, and what is kept for that.
        let mut sources = sources.0;
        for source in &mut sources {
            source.motion = source_motion(&source.ty, source.reader(), options.moves);
        }
        for id in leaving {
            sources[id.0].motion.let_go();
        }
        let moving: Vec<Motion> = sources.iter().map(|s| s.motion.clone()).collect();
        let motions = motions(&plan, &order, &rules, &reads, &moving);
        let needed = needs(
            &plan,
            &order,
            &mut rules,
            &motions,
            root,
            options.whole,
            options.every_node,
        );
        for (index, source) in sources.iter_mut().enumerate() {
            let id = SourceId(index);
            let asked = order.iter().any(|&node| {
                let own = reads.sources.get(&node);
                let looked_up = own == Some(&id) && needed[node.index()];
                looked_up || own.is_none() && rules.get(node).sources().contains(&id)
            });
            source.drops = !asked && source.motion.only_come();
        }

        Ok(View {
            from,
            passes_errors: false,
            watched: watched.to_vec(),
            motions,
            options,
            reads,
            changes: vec![None; plan.len()],
            plan,
            root,
            catalog: catalog.clone(),
            order,
            rules,
            sources,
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

    /// Whether the result is a list whose rows only come, each after those
    /// there are, and never change.
    pub fn rows_only_come(&self) -> bool {
        let motion = &self.motions[self.root.index()];
        motion.only_come() && !motion.rows().anywhere
    }

    /// Whether an error in the result would never go again.
    pub fn errors_stay(&self) -> bool {
        self.motions[self.root.index()].only_come()
    }

    /// Each source's name, whether it changes, and whether its rows are kept.
    pub(super) fn source_states(&self) -> impl Iterator<Item = (String, bool, bool)> + '_ {
        self.sources
            .iter()
            .map(|state| (state.name.clone(), state.motion.changes(), !state.drops))
    }

    /// What each node keeps between steps, as entries and about how many
    /// bytes they are; a source's rows are its node's. Nodes that keep nothing
    /// are left out.
    pub fn kept(&self) -> Vec<(NodeId, usize, usize)> {
        let mut counted = Vec::new();
        let mut kept = Vec::new();
        for &node in &self.order {
            let mut held = self.rules.get(node).kept();
            if let Some(&source) = self.reads.sources.get(&node) {
                let value = &self.sources[source.0].value;
                if let (false, Held::List(rows)) = (counted.contains(&source), value) {
                    held.entries += rows.len();
                    held.bytes += value.bytes();
                    counted.push(source);
                }
            }
            if held.entries > 0 {
                kept.push((node, held.entries, held.bytes));
            }
        }
        kept
    }

    /// The whole result now, computed by lookups.
    pub fn value(&self) -> Held {
        assert!(self.options.whole, "a view made without its whole value");
        assert!(self.steps > 0, "a view has no value before its first step");
        let look = self.look();
        look.get(self.root, &way(&[]), When::After)
    }

    /// Drops everything kept for the group `id` of the node `group`, at no
    /// `K`, without computing a change.
    #[cfg(feature = "std")]
    pub(super) fn forget(&mut self, group: NodeId, id: &Key) {
        let prefix = path_key(std::slice::from_ref(id));
        let look = Look::new(&self.plan, &self.catalog, &self.rules, &self.sources);
        self.rules.get(group).forget(id, &look);
        for &node in &self.order {
            let rule = self.rules.get(node);
            if rule.depth() == 0 {
                continue;
            }
            for (_, table) in rule.tables() {
                table.forget(&prefix);
            }
        }
    }

    /// Whether the rows of the source are dropped after each step.
    #[cfg(feature = "std")]
    pub(super) fn drops(&self, source: SourceId) -> bool {
        self.sources[source.0].drops
    }

    /// Takes the rows `ids` from a source, without a change of the result:
    /// for rows that nothing will look up again.
    #[cfg(feature = "std")]
    pub(super) fn forget_rows(
        &mut self,
        source: SourceId,
        ids: Vec<Key>,
    ) -> Result<(), ExecutionError> {
        self.sources[source.0].forget(ids)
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
                let given = node == self.root || self.watched.contains(&node);
                given.then(|| Change::Set(look.get(node, &[], When::After)))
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
        if !self.options.every_node {
            let asked = self.watched.iter().chain([&self.root]);
            let asked: Vec<(NodeId, Option<Change>)> = asked
                .map(|&node| (node, made[node.index()].take()))
                .collect();
            made = vec![None; self.plan.len()];
            for (node, change) in asked {
                made[node.index()] = change;
            }
        }
        self.changes = made;
        self.steps += 1;
        self.drop_unasked();

        // Where the result holds an error, its change waits.
        let change = self.changes[self.root.index()].clone();
        if self.passes_errors {
            return Ok(StepResult {
                change,
                error: None,
            });
        }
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

    /// A step is over: drops what nothing will ask for again.
    fn drop_unasked(&mut self) {
        for &node in &self.order {
            self.rules.get(node).end();
        }
        for state in &mut self.sources {
            // A null stays a null: only a list has rows to drop.
            if state.drops && matches!(state.value, Held::List(_)) {
                state.value = Held::List(Rows::from_keyed([]));
                state.before = state.value.clone();
                state.change = None;
            }
        }
    }
}
