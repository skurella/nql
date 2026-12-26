//! `View`: a query kept current.

use std::sync::Arc;

use super::errors::Errors;
use super::lookup::{way, Look};
use super::rules::{rule_for, Reads, Rules};
use super::save::{Noted, Told};
use super::tables::When;
use super::walk::Walk;
use crate::change::{apply, diff, Change, Held};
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
    pub ty: NqlType,
    pub reader: Arc<dyn Reader>,
    pub value: Held,
    /// The value when the step started.
    pub before: Held,
    pub change: Option<Change>,
    /// For saving: what of `value` differs from what was saved.
    pub noted: Option<Noted>,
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
    /// sources of `catalog`.
    pub fn new(plan: &Plan, root: NodeId, catalog: &SchemaCatalog) -> Result<View, ExecutionError> {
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

        Ok(View {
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
            told: Told::default(),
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

    /// The whole result now, computed by lookups.
    pub fn value(&self) -> Held {
        assert!(self.steps > 0, "a view has no value before its first step");
        let look = self.look();
        look.get(self.root, &way(&[]), When::After)
    }

    pub(super) fn read(&self, state: &SourceState) -> Result<Held, ExecutionError> {
        read(&self.catalog, state)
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
                let value = read(&self.catalog, state)?;
                state.value = value;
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
                    state.value = value;
                    state.before = state.value.clone();
                    None
                }
                SourceChange::Value(value) => diff(&state.value, &value),
            };
            let Some(change) = change else {
                continue;
            };
            state.value = apply(&state.value, &change)
                .map_err(|e| ExecutionError(format!("source '{}': {e}", state.name)))?;
            if let Some(noted) = &mut state.noted {
                noted.note(&change);
            }
            state.change = match state.change.take() {
                Some(earlier) => earlier.then(change),
                None => Some(change),
            };
        }
        Ok(())
    }
}

/// The value of a source as it is.
fn read(catalog: &SchemaCatalog, state: &SourceState) -> Result<Held, ExecutionError> {
    let source = Source {
        ty: state.ty.clone(),
        reader: state.reader.clone(),
    };
    let value = Executor::new(catalog).scan(&source, &Request::default())?;
    Ok(Held::new(value, &state.ty))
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
        noted: None,
    });
    SourceId(sources.len() - 1)
}
