//! `View`: a query kept current.

use std::sync::Arc;

use super::analysis::{motions, needs, source_motion, Moves};
use super::errors::Errors;
use super::lookup::{way, Look};
use super::motion::Motion;
use super::rules::{rule_for, Reads, Rules};
use super::tables::{Size, When};
use super::walk::Walk;
use crate::change::{apply, diff, Change, Entry, Held, Key, Rows};
use crate::error::ExecutionError;
use crate::exec::read::address;
use crate::exec::recurse::placeholders;
use crate::exec::Executor;
use crate::package::{Reader, Request, Source};
use crate::plan::catalog::SchemaCatalog;
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::plan::slots::{post_order, slots};
use crate::types::element::Kind;
use crate::types::ty::{element_of, NqlType};

/// One of the things a view reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SourceId(pub usize);

/// What a source is, for whoever brings its changes.
#[derive(Clone)]
pub struct SourceInfo<'v> {
    pub id: SourceId,
    /// The catalog's name, or the link's.
    pub name: &'v str,
    /// The type of its whole value.
    pub ty: &'v NqlType,
    /// What reads it, which says how it changes.
    pub reader: &'v Arc<dyn Reader>,
}

/// What happened to a source's whole value since the last step. In the first
/// step, `Value` says what a source holds at the start, so that it is not
/// read, and `Change` changes what is read.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum SourceChange {
    Change(Change),
    /// What it holds now; the view finds what differs.
    Value(Held),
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

pub(super) struct SourceState {
    name: String,
    ty: NqlType,
    pub reader: Arc<dyn Reader>,
    pub value: Held,
    /// The value when the step started.
    pub before: Held,
    pub change: Option<Change>,
    motion: Motion,
    /// Its rows are dropped after each step: they only come, and nothing
    /// asks for one again.
    drops: bool,
    /// The last place of a row that came, where rows only come after it.
    last: Option<Key>,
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
    /// What can happen to each node's value.
    pub(super) motions: Vec<Motion>,
    pub(super) options: ViewOptions,
    reads: Reads,
    pub(super) steps: u64,
    errors: Errors,
    /// The result's change since the last one given, while it is an error.
    pending: Option<Change>,
    /// A read that failed, which ends the view.
    failed: Option<ExecutionError>,
}

impl View {
    /// A view of the plan `root`, as built and not pushed down, over the
    /// sources of `catalog`.
    pub fn new(
        plan: &Plan,
        root: NodeId,
        catalog: &SchemaCatalog,
        options: ViewOptions,
    ) -> Result<View, ExecutionError> {
        let mut reachable = post_order(plan, root);
        reachable.sort_unstable();
        let needed = placeholders(plan, &reachable);
        let bound = |node: &NodeId| needed.get(node).is_some_and(|n| !n.is_empty());

        // The sources, one per reader, and what reads them.
        let mut sources: Vec<SourceState> = Vec::new();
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
                    let id = register(&mut sources, key, &source.ty, &source.reader);
                    reads.sources.insert(node, id);
                }
                NodeKind::Link { link, .. } if link.to.is_empty() && link.on.is_empty() => {
                    let id = register(&mut sources, &link.name, &link.ty, &link.reader);
                    reads.sources.insert(node, id);
                }
                NodeKind::Link { link, .. } if !link.to.is_empty() => {
                    let ty = match link.ty.kind {
                        Kind::List(_) => link.ty.clone(),
                        _ => {
                            let mut row = element_of(&link.ty).clone();
                            row.optional = false;
                            let alignment = crate::types::cardinality::Alignment::catalog("target");
                            NqlType::list(alignment, row, false)
                        }
                    };
                    let id = register(&mut sources, &link.name, &ty, &link.reader);
                    reads.others.insert(node, vec![id]);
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
                for inner in post_order(plan, body) {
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
            rules.0[node.index()] = Some(rule_for(plan, node, &reads));
        }

        // What can happen to each node, and what is kept for that.
        for source in &mut sources {
            source.motion = source_motion(&source.ty, &source.reader, options.moves);
        }
        let moving: Vec<Motion> = sources.iter().map(|s| s.motion.clone()).collect();
        let motions = motions(plan, &order, &rules, &reads, &moving);
        let needed = needs(
            plan,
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
                let looked_up = reads.sources.get(&node) == Some(&id) && needed[node.index()];
                looked_up
                    || rules.get(node).sources().contains(&id) && !reads.sources.contains_key(&node)
            });
            source.drops = !asked && source.motion.only_come();
        }

        Ok(View {
            motions,
            options,
            reads,
            plan: plan.clone(),
            root,
            catalog: catalog.clone(),
            order,
            rules,
            sources,
            changes: vec![None; plan.len()],
            steps: 0,
            errors: Errors::default(),
            pending: None,
            failed: None,
        })
    }

    pub fn sources(&self) -> impl Iterator<Item = SourceInfo<'_>> {
        self.sources
            .iter()
            .enumerate()
            .map(|(index, state)| SourceInfo {
                id: SourceId(index),
                name: &state.name,
                ty: &state.ty,
                reader: &state.reader,
            })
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

    pub(super) fn look(&self) -> Look<'_> {
        Look::new(&self.plan, &self.catalog, &self.rules, &self.sources)
    }

    fn run(
        &mut self,
        changes: Vec<(SourceId, SourceChange)>,
    ) -> Result<StepResult, ExecutionError> {
        let first = self.steps == 0;
        self.take(changes, first)?;
        for &node in &self.order {
            self.rules.get(node).begin();
        }

        // Each node's change, its inputs' being made before it.
        let mut made: Vec<Option<Change>> = vec![None; self.plan.len()];
        let look = Look::new(&self.plan, &self.catalog, &self.rules, &self.sources);
        for &node in &self.order {
            let rule = self.rules.get(node);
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
            made[node.index()] = if first {
                // Rows are inserted where a rule keeps something, and the
                // result is given whole.
                let inserted = rule.keeps().then(|| walk.insert(&mut Vec::new()));
                (node == self.root).then(|| {
                    let value = inserted.unwrap_or_else(|| look.get(node, &[], When::After));
                    Change::Set(value)
                })
            } else {
                let inputs: Vec<Option<&Change>> = rule
                    .inputs()
                    .iter()
                    .map(|input| made[input.index()].as_ref())
                    .collect();
                walk.walk(&mut Vec::new(), &inputs)
            };
        }
        if let Some(error) = look.failure.borrow_mut().take() {
            return Err(error);
        }
        drop(look);
        if !self.options.every_node {
            let root = made[self.root.index()].take();
            made = vec![None; self.plan.len()];
            made[self.root.index()] = root;
        }
        self.changes = made;
        self.steps += 1;
        self.drop_unasked();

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

    /// A step is over: drops what nothing will ask for again.
    fn drop_unasked(&mut self) {
        for &node in &self.order {
            self.rules.get(node).end();
        }
        for state in &mut self.sources {
            if state.drops {
                state.value = Held::List(Rows::from_keyed([]));
                state.before = state.value.clone();
                state.change = None;
            }
        }
    }

    /// Brings each source to what it holds now, keeping what it held before.
    fn take(
        &mut self,
        changes: Vec<(SourceId, SourceChange)>,
        first: bool,
    ) -> Result<(), ExecutionError> {
        // At the start, the sources not given are read.
        if first {
            let given: Vec<SourceId> = changes
                .iter()
                .filter(|(_, change)| matches!(change, SourceChange::Value(_)))
                .map(|(id, _)| *id)
                .collect();
            for (index, state) in self.sources.iter_mut().enumerate() {
                if given.contains(&SourceId(index)) {
                    continue;
                }
                let source = Source {
                    ty: state.ty.clone(),
                    reader: state.reader.clone(),
                };
                let value = Executor::new(&self.catalog).scan(&source, &Request::default())?;
                state.value = Held::new(value, &state.ty);
                state.last = last_place(&state.value);
            }
        }
        for state in &mut self.sources {
            state.before = state.value.clone();
            state.change = None;
        }

        for (id, change) in changes {
            let Some(state) = self.sources.get_mut(id.0) else {
                return Err(ExecutionError(format!("no source {}", id.0)));
            };
            let change = match change {
                SourceChange::Change(change) => Some(change),
                SourceChange::Value(value) if first => {
                    state.last = last_place(&value);
                    state.value = value;
                    state.before = state.value.clone();
                    None
                }
                SourceChange::Value(_) if state.drops => {
                    return Err(ExecutionError(format!(
                        "source '{}': given whole, though its rows only come",
                        state.name
                    )));
                }
                SourceChange::Value(value) => diff(&state.value, &value),
            };
            let Some(change) = change else {
                continue;
            };
            state.follow_motion(&change)?;
            state.value = apply(&state.value, &change)
                .map_err(|e| ExecutionError(format!("source '{}': {e}", state.name)))?;
            state.change = match state.change.take() {
                Some(earlier) => earlier.then(change),
                None => Some(change),
            };
        }
        Ok(())
    }
}

/// The last place of a list.
fn last_place(value: &Held) -> Option<Key> {
    match value {
        Held::List(rows) => rows.last().map(|(_, place, _)| place),
        _ => None,
    }
}

impl SourceState {
    /// Refuses a change that the source's motion says cannot come, on which
    /// what was dropped depends.
    fn follow_motion(&mut self, change: &Change) -> Result<(), ExecutionError> {
        let refuse = |what: &str| Err(ExecutionError(format!("source '{}': {what}", self.name)));
        if !self.motion.changes() {
            return refuse("changed, though nothing said it would");
        }
        if !self.motion.only_come() {
            return Ok(());
        }
        let Change::List(list) = change else {
            return refuse("its value is replaced, though its rows only come");
        };
        let grows = !self.motion.rows().anywhere;
        let mut last = self.last.clone();
        for (id, entry) in list.entries() {
            let Entry::Insert { place, .. } = entry else {
                return refuse("a row changes or goes, though its rows only come");
            };
            let place = place.as_ref().unwrap_or(id);
            if grows && self.last.as_ref().is_some_and(|before| place <= before) {
                return refuse("a row comes before the last, though it only grows");
            }
            if last.as_ref().is_none_or(|last| place > last) {
                last = Some(place.clone());
            }
        }
        self.last = last;
        Ok(())
    }
}

/// The source read by `reader`, registered once.
fn register(
    sources: &mut Vec<SourceState>,
    name: &str,
    ty: &NqlType,
    reader: &Arc<dyn Reader>,
) -> SourceId {
    let found = sources
        .iter()
        .position(|state| address(&state.reader) == address(reader));
    if let Some(index) = found {
        return SourceId(index);
    }
    let nothing = Held::Value(crate::types::value::Value::Null);
    sources.push(SourceState {
        name: name.to_string(),
        ty: ty.clone(),
        reader: reader.clone(),
        value: nothing.clone(),
        before: nothing,
        change: None,
        motion: Motion::leaf(false),
        drops: false,
        last: None,
    });
    SourceId(sources.len() - 1)
}
