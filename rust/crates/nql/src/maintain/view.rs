//! `View`: a query kept current.

use std::collections::BTreeSet;

use super::analysis::{motions, needs, source_motion, Moves};
use super::bulk::{Bulk, Computed};
#[cfg(feature = "std")]
use super::closing::Closing;
use super::errors::Errors;
#[cfg(feature = "std")]
use super::finality::Until;
use super::lookup::{way, Look};
use super::motion::Motion;
use super::rules::filter::Filter;
use super::rules::{rule_for, At, Grouped, Reads, Rules, Updated, Was};
use super::save::Told;
use super::sources::{self, SourceChange, SourceId, SourceInfo, SourceState, Sources};
use super::tables::{path_key, Size, When};
use super::walk::{Touched, Walk};
use crate::change::{diff, Change, Entry, Held, Key, ListChange, Rows, Step};
use crate::error::ExecutionError;
use crate::exec::recurse::placeholders;
use crate::optimize::{lifted_out, links_as_matches, matches, tables_once, Rewritten};
use crate::package::TableChange;
use crate::plan::catalog::SchemaCatalog;
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::plan::ops::Operation;
use crate::plan::slots::{post_order, slots};
use crate::types::ty::{list_depth, strip};
use crate::types::value::Value;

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
    // A database's table is kept as one source, however many rows read it.
    let next = tables_once(&plan, root);
    apply(next, &mut plan, &mut root);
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

/// The filters of the result's rows: those reached from the root without
/// passing what reads many rows into one.
fn result_filters(plan: &Plan, root: NodeId) -> Vec<NodeId> {
    let mut found = Vec::new();
    let mut seen = BTreeSet::new();
    let mut open = vec![root];
    while let Some(node) = open.pop() {
        if !seen.insert(node) {
            continue;
        }
        match plan.kind(node) {
            NodeKind::GroupBy { .. } | NodeKind::Aggregate { .. } | NodeKind::Match { .. } => {
                continue;
            }
            NodeKind::Filter { predicate, .. } if list_depth(plan.ty(*predicate)) == 1 => {
                found.push(node);
            }
            _ => {}
        }
        open.extend(slots(plan.kind(node)).iter().map(|slot| slot.child));
    }
    found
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
    /// The rows that came to the result, where they are asked for as they are
    /// ([`View::give_rows`]) and could be given without a change.
    pub rows: Vec<Value>,
}

/// What rows did to the groups of the node `node`, whose members are not kept.
fn group_change(look: &Look, node: NodeId, came: &[Grouped]) -> Option<Change> {
    let entries = came.iter().filter_map(|came| {
        let entry = match &came.was {
            Was::Not => {
                let key = [Step::Id(came.group.clone()), Step::Field(0)];
                let key = look.get(node, &key, When::After);
                let none = Held::List(Rows::from_keyed([]));
                Entry::Insert {
                    place: Some(came.place.clone()),
                    value: Held::Struct(vec![key, none].into()),
                }
            }
            Was::There => return None,
            Was::Elsewhere(key) => Entry::Update {
                place: Some(came.place.clone()),
                change: key.clone().and_then(|key| Change::fields(vec![(0, key)])),
            },
        };
        Some((came.group.clone(), entry))
    });
    ListChange::build(entries.collect())
}

/// What rows did to the lists of the groups' rows, which are not kept.
fn lists_change(came: &[Grouped]) -> Option<Change> {
    let entries = came.iter().filter_map(|came| {
        let entry = match came.was {
            Was::Not => Entry::Insert {
                place: Some(came.place.clone()),
                value: Held::List(Rows::from_keyed([])),
            },
            Was::There => return None,
            Was::Elsewhere(_) => Entry::Update {
                place: Some(came.place.clone()),
                change: None,
            },
        };
        Some((came.group.clone(), entry))
    });
    ListChange::build(entries.collect())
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
    /// Each node's change in the last step, where every node is checked;
    /// otherwise only the watched node's.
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
    /// How rows that only come are taken without a walk, where they can be.
    bulk: Option<Bulk>,
    /// Whether columns were given up, for an error: for good, and saved.
    pub(super) walks: bool,
    /// Whether rows that come to the result are given as rows.
    as_rows: bool,
    /// Those of the step that is being made.
    came: Vec<Value>,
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
        View::of((plan, root, from), catalog, options, &[], &[], &[])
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
        let by_row = result_filters(&plan, root);
        let mut view = View::of(
            (plan, root, from),
            catalog,
            options,
            &watched,
            &leaving,
            &by_row,
        )?;
        view.passes_errors = true;
        // Rows of sessions that are given leave their group, whose key stays
        // written as its first member had it.
        if until.sessions.is_some() {
            for &node in &view.order {
                if let Some(rule) = view.rules.get_mut(node) {
                    rule.pin_keys();
                }
            }
        }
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
        View::of((plan, root, from), catalog, options, &[], &[], &[])
    }

    fn of(
        (plan, root, from): (Plan, NodeId, Vec<NodeId>),
        catalog: &SchemaCatalog,
        options: ViewOptions,
        watched: &[NodeId],
        leaving: &[SourceId],
        by_row: &[NodeId],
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
                NodeKind::Link { producer, link, .. }
                    if link.to.is_empty() && link.on.is_empty() =>
                {
                    if list_depth(plan.ty(*producer)) > 0 {
                        return Err(ExecutionError(format!(
                            "'{}' is read for each row of a list, which a view does not do",
                            link.name
                        )));
                    }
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
            rules.0[node.index()] = Some(match by_row.contains(&node) {
                true => Box::new(Filter::new(&plan, node).errors_by_row()),
                false => rule_for(&plan, node, &reads),
            });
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

        let bulk = Bulk::find(
            &plan, root, catalog, &order, &rules, &reads, &sources, &motions,
        );

        Ok(View {
            bulk,
            walks: false,
            as_rows: false,
            came: Vec::new(),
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

    /// Asks for the rows that come to the result, where it is a list whose
    /// rows only come: a step then may give them as `rows` and no change.
    pub fn give_rows(&mut self) {
        self.as_rows = self.rows_only_come();
    }

    /// Keeps to the walk, for tests that compare the two.
    #[doc(hidden)]
    pub fn without_bulk(&mut self) {
        self.bulk = None;
    }

    /// Walks from here on: there has been an error where rows are taken as
    /// columns.
    pub(super) fn give_up_columns(&mut self) {
        self.bulk = None;
        self.walks = true;
    }

    /// Whether rows that come are taken without a walk.
    pub fn takes_columns(&self) -> bool {
        self.bulk.is_some()
    }

    /// Whether the result is a list whose rows only come and never change, so
    /// that each can be passed on as it comes.
    pub fn rows_only_come(&self) -> bool {
        // A sort puts each row among those there are: its order is what the
        // query asks for, which arrival would not keep.
        let sorts = self.order.iter().any(|&node| {
            let kind = self.plan.kind(node);
            matches!(
                kind,
                NodeKind::Apply {
                    operation: Operation::Sort { .. },
                    ..
                }
            )
        });
        !sorts && self.motions[self.root.index()].only_come()
    }

    /// For rows that are final as they come: an error is its row's, which
    /// whoever takes them leaves out. Called before the first step.
    pub fn errors_by_row(&mut self) {
        for node in result_filters(&self.plan, self.root) {
            let filter = Filter::new(&self.plan, node).errors_by_row();
            self.rules.0[node.index()] = Some(Box::new(filter));
        }
        self.passes_errors = true;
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
        if self.bulk.is_some() {
            return self.run_columns(changes);
        }
        let change = self.walk_step(changes)?;
        Ok(self.given(change))
    }

    /// A step where rows that come are taken as columns; any other change is
    /// walked.
    fn run_columns(
        &mut self,
        changes: Vec<(SourceId, SourceChange)>,
    ) -> Result<StepResult, ExecutionError> {
        let first = self.steps == 0;
        let bulk = self.bulk.as_ref().expect("a way to take columns");
        let source = SourceId(bulk.source);
        let changes = changes.into_iter().map(|(id, change)| (id.0, change));
        let came = match bulk.came(changes.collect(), first) {
            Ok(came) => came,
            Err(changes) => {
                let changes = changes.into_iter().map(|(id, c)| (SourceId(id), c));
                let change = self.walk_step(changes.collect())?;
                return Ok(self.given(change));
            }
        };

        if came.places.is_empty() && !first {
            let change = self.walk_step(Vec::new())?;
            return Ok(self.given(change));
        }

        // What the rules keep is made for no rows before the first are taken.
        let start = match first {
            true => {
                let none = SourceChange::Table(TableChange::Rows(Vec::new()));
                self.walk_step(vec![(source, none)])?
            }
            false => None,
        };
        let bulk = self.bulk.as_ref().expect("a way to take columns");
        match bulk.compute(&self.plan, &self.catalog, came) {
            Ok(computed) => {
                let change = self.take_columns(computed, first)?;
                Ok(self.given(change))
            }
            // An error value: walked from here on.
            Err(came) => {
                self.give_up_columns();
                let rows = came.places.into_iter().zip(came.rows).collect();
                let rows = SourceChange::Table(TableChange::Append { part: 0, rows });
                let change = self.walk_step(vec![(source, rows)])?;
                // At the start the result is given whole.
                let change = match (start, change) {
                    (Some(start), Some(change)) => start.then(change),
                    (start, change) => start.or(change),
                };
                Ok(self.given(change))
            }
        }
    }

    /// The step of rows computed by the executor: the rules take their
    /// columns, and the nodes after them are walked.
    fn take_columns(
        &mut self,
        mut computed: Computed,
        first: bool,
    ) -> Result<Option<Change>, ExecutionError> {
        let bulk = self.bulk.as_ref().expect("a way to take columns");
        let all = bulk.plan.drivers.first().expect("a driver");
        let all = computed.places[all.index()].clone().expect("places");
        self.sources[bulk.source].arrived(&all)?;
        for &node in &self.order {
            self.rules.get(node).begin();
        }
        let grouped = bulk.keep(&self.plan, &self.rules, &computed);

        // The changes of the folds and the groups.
        let mut made: Vec<Option<Change>> = vec![None; self.plan.len()];
        let look = Look::new(&self.plan, &self.catalog, &self.rules, &self.sources);
        for &node in &bulk.plan.folds {
            let rule = self.rules.get(node);
            let at = At { node, row: &[] };
            made[node.index()] = match Updated::compared(rule, at, &look) {
                Updated::Change(change) => change,
                Updated::Touched(_) => panic!("an aggregate's change"),
            };
        }
        for (group, came) in bulk.plan.groups.iter().zip(&grouped) {
            made[group.node.index()] = group_change(&look, group.node, came);
            for &node in &group.values {
                made[node.index()] = lists_change(came);
            }
            for &node in &group.aggregates {
                made[node.index()] = self.aggregate_change(&look, node, came);
            }
        }

        // The nodes after them, walked.
        for &node in &bulk.plan.end {
            if self.order.binary_search(&node).is_err() {
                continue;
            }
            let rule = self.rules.get(node);
            let changes_of = |inputs: &[NodeId]| {
                let inputs = inputs.iter();
                let changes: Vec<Option<&Change>> =
                    inputs.map(|input| made[input.index()].as_ref()).collect();
                changes
            };
            let outer = rule.outer().map_or(&[][..], |(_, outer)| outer);
            let walk = Walk {
                look: &look,
                node,
                rule,
                all: false,
            };
            let (inputs, outer) = (changes_of(rule.inputs()), changes_of(outer));
            rule.prepare(&look, Some(&inputs));
            made[node.index()] = walk.walk(&mut Vec::new(), &inputs, &outer, &Touched::default());
        }

        // The rows themselves, or the root's change.
        let change = if bulk.gives_rows {
            let element = strip(self.plan.ty(self.root), 1);
            let places = computed.places[self.root.index()].take().expect("places");
            let Some(Value::List(rows)) = computed.values[self.root.index()].take() else {
                panic!("rows that are not a list");
            };
            if self.as_rows {
                self.came = rows;
                let failed = look.failure.borrow_mut().take();
                drop(look);
                return self.close(failed, None, made);
            }
            let rows = places.iter().cloned().zip(rows);
            let rows = rows.map(|(place, row)| (place, Held::new(row, element)));
            match first {
                true => {
                    let rows = rows.map(|(place, row)| (place.clone(), place, row));
                    Some(Change::Set(Held::List(Rows::from_keyed(rows))))
                }
                false => ListChange::build(
                    rows.map(|(place, value)| (place, Entry::Insert { place: None, value }))
                        .collect(),
                ),
            }
        } else if first {
            Some(Change::Set(look.get(self.root, &[], When::After)))
        } else {
            made[self.root.index()].take()
        };
        let failed = look.failure.borrow_mut().take();
        drop(look);
        self.close(failed, change, made)
    }

    /// Ends a step taken by columns, with the root's change.
    fn close(
        &mut self,
        failed: Option<ExecutionError>,
        change: Option<Change>,
        made: Vec<Option<Change>>,
    ) -> Result<Option<Change>, ExecutionError> {
        if let Some(error) = failed {
            return Err(error);
        }
        self.changes = vec![None; self.plan.len()];
        for &node in &self.watched {
            self.changes[node.index()] = made[node.index()].clone();
        }
        if self.options.every_node || self.watched.contains(&self.root) {
            self.changes[self.root.index()] = change.clone();
        }
        self.steps += 1;
        self.drop_unasked();
        Ok(change)
    }

    /// The change of a grouped aggregate, group by group.
    fn aggregate_change(&self, look: &Look, node: NodeId, came: &[Grouped]) -> Option<Change> {
        let rule = self.rules.get(node);
        let entries = came.iter().map(|came| {
            let row = std::slice::from_ref(&came.group);
            let at = At { node, row };
            let after = look.row(rule, at, When::After);
            let entry = match came.was {
                Was::Not => Entry::Insert {
                    place: Some(came.place.clone()),
                    value: after,
                },
                Was::There | Was::Elsewhere(_) => Entry::Update {
                    place: matches!(came.was, Was::Elsewhere(_)).then(|| came.place.clone()),
                    change: diff(&look.row(rule, at, When::Before), &after),
                },
            };
            (came.group.clone(), entry)
        });
        ListChange::build(entries.collect())
    }

    /// Each node's change, its inputs' being made before it; gives the root's.
    fn walk_step(
        &mut self,
        changes: Vec<(SourceId, SourceChange)>,
    ) -> Result<Option<Change>, ExecutionError> {
        let first = self.steps == 0;
        sources::take(&mut self.sources, &self.catalog, changes, first)?;
        for &node in &self.order {
            self.rules.get(node).begin();
        }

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
        // Rows are taken as columns on top of no error.
        let errored = self.bulk.as_ref().is_some_and(|bulk| {
            let mut taken = bulk.taken().filter(|node| self.order.contains(node));
            taken.any(|node| match first {
                true => holds_error(&Change::Set(look.get(node, &[], When::After))),
                false => made[node.index()].as_ref().is_some_and(holds_error),
            })
        });
        if let Some(error) = look.failure.borrow_mut().take() {
            return Err(error);
        }
        drop(look);
        if errored {
            self.give_up_columns();
        }
        // The result's change is the caller's alone, so that it is freed when
        // they are done with it and not in the next step.
        let root = match self.options.every_node {
            true => made[self.root.index()].clone(),
            false => {
                let watched: Vec<(NodeId, Option<Change>)> = (self
                    .watched
                    .iter()
                    .map(|&node| (node, made[node.index()].clone())))
                .collect();
                let root = made[self.root.index()].take();
                made = vec![None; self.plan.len()];
                for (node, change) in watched {
                    made[node.index()] = change;
                }
                root
            }
        };
        self.changes = made;
        self.steps += 1;
        self.drop_unasked();
        Ok(root)
    }

    /// What a step gives: the change, unless the result holds an error, where
    /// it waits.
    fn given(&mut self, change: Option<Change>) -> StepResult {
        if self.passes_errors {
            return StepResult {
                change,
                rows: Vec::new(),
                error: None,
            };
        }
        if let Some(change) = &change {
            self.errors.apply(change);
        }
        // What a state is to add to the change that waits.
        let kept = self.told.pending.noting && self.errors.first().is_some();
        let added = change.clone().filter(|_| kept);
        let change = match (self.pending.take(), change) {
            (Some(before), Some(change)) => before.then(change),
            (before, change) => before.or(change),
        };
        if self.errors.first().is_none() || change.is_none() {
            self.told.pending.clear();
        } else if let Some(added) = added {
            self.told.pending.add(added);
        }
        match self.errors.first() {
            Some(message) => {
                self.pending = change;
                StepResult {
                    change: None,
                    error: Some(ExecutionError(message.to_string())),
                    rows: Vec::new(),
                }
            }
            None => StepResult {
                change,
                error: None,
                rows: std::mem::take(&mut self.came),
            },
        }
    }

    /// A step is over: drops what nothing will ask for again.
    fn drop_unasked(&mut self) {
        for &node in &self.order {
            self.rules.get(node).end();
        }
        for state in &mut self.sources {
            // The step's change is freed now, not when the next one comes.
            if !self.options.every_node {
                state.change = None;
            }
            // A null stays a null: only a list has rows to drop.
            if state.drops && matches!(state.value, Held::List(_)) {
                state.value = Held::List(Rows::from_keyed([]));
                state.before = state.value.clone();
                state.change = None;
            }
        }
    }
}

/// Whether what `change` brings holds an error value.
fn holds_error(change: &Change) -> bool {
    let mut errors = Errors::default();
    errors.apply(change);
    errors.first().is_some()
}
