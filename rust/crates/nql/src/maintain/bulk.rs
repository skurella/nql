//! Rows that only came to a source, taken as columns: the nodes that act on
//! each row by itself are evaluated by the executor on the new rows alone, and
//! what they give is handed to the rules that keep something. No walk and no
//! lookup of a row. The nodes after those are walked as ever.

use std::collections::HashMap;
use std::sync::Arc;

use super::motion::Motion;
use super::rules::{Grouped, Reads, Rules};
use super::sources::{SourceChange, SourceState};
use crate::change::{Change, Entry, Held, Key};
use crate::exec::stream::{acts_per_row, folds};
use crate::exec::{first_error, Executor};
use crate::package::TableChange;
use crate::plan::catalog::SchemaCatalog;
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::plan::slots::slots;
use crate::types::element::Kind;
use crate::types::ty::{is_optional_at, list_depth};
use crate::types::value::{Value, ValueKey};

/// How the rows that come go through the plan.
#[derive(Default)]
pub(super) struct Appending {
    /// The nodes that are the new rows.
    pub drivers: Vec<NodeId>,
    /// The nodes that no row changes.
    fixed: Vec<NodeId>,
    /// The nodes that give for the new rows their part of what they give for
    /// all, in order.
    rows: Vec<NodeId>,
    /// The aggregates of the whole list.
    pub folds: Vec<NodeId>,
    pub groups: Vec<AppendingGroup>,
    /// The nodes that run after, on what was folded and grouped, in order.
    pub end: Vec<NodeId>,
}

/// A group of the new rows.
pub(super) struct AppendingGroup {
    pub node: NodeId,
    /// The nodes made of each group's rows, in order.
    nodes: Vec<NodeId>,
    /// The aggregates of each group's rows.
    pub aggregates: Vec<NodeId>,
    /// The reads of `value`, the groups' lists of rows.
    pub values: Vec<NodeId>,
}

/// What a node is to the rows that come.
#[derive(Clone, Copy, PartialEq)]
enum Stage {
    /// The same whatever comes.
    Fixed,
    /// A part per row.
    Rows,
    Group(usize),
    /// The groups' keys, or read of them.
    Key(usize),
    /// A part per row of each group.
    Members(usize),
    /// Each group's key and rows together, which only says that it is there.
    Carrier(usize),
    /// Made of what rules keep.
    After,
}

/// Each node's part in taking rows of the source that `drivers` read, where
/// all can be taken: each node takes them by itself, folds or groups them, or
/// reads only what those give.
fn classify(plan: &Plan, root: NodeId, order: &[NodeId], drivers: &[NodeId]) -> Option<Appending> {
    let mut found = Appending::default();
    let mut stages: HashMap<NodeId, Stage> = HashMap::new();
    for &id in order {
        let children: Vec<Stage> = slots(plan.kind(id))
            .iter()
            .map(|slot| stages.get(&slot.child).copied().unwrap_or(Stage::Fixed))
            .collect();
        let stage = if drivers.contains(&id) {
            found.drivers.push(id);
            Stage::Rows
        } else if children.iter().all(|stage| *stage == Stage::Fixed) {
            found.fixed.push(id);
            Stage::Fixed
        } else {
            stage(plan, id, &children, &stages, &mut found)?
        };
        stages.insert(id, stage);
    }
    // A group's members are kept for nothing else, so the result shows none.
    let shows_members = matches!(
        stages.get(&root),
        Some(Stage::Group(_) | Stage::Members(_) | Stage::Carrier(_))
    );
    (!shows_members).then_some(found)
}

/// The stage of a node that reads something that rows change.
fn stage(
    plan: &Plan,
    id: NodeId,
    children: &[Stage],
    stages: &HashMap<NodeId, Stage>,
    found: &mut Appending,
) -> Option<Stage> {
    let is = |node: &NodeId, wanted: Stage| stages.get(node) == Some(&wanted);
    let members = children.iter().find_map(|stage| match stage {
        Stage::Members(group) => Some(*group),
        _ => None,
    });
    let reads = |wanted: fn(&Stage) -> bool| children.iter().any(wanted);

    // What is made of each group's rows.
    if let Some(group) = members {
        let own = [Stage::Fixed, Stage::Members(group), Stage::Key(group)];
        if !children.iter().all(|stage| own.contains(stage)) {
            return None;
        }
        return match plan.kind(id) {
            NodeKind::Aggregate { operand, .. }
                if plan.context_depth(id) == 1 && list_depth(plan.ty(id)) == 1 =>
            {
                let of_rows = is(operand, Stage::Members(group)) && folds(plan, id);
                found.groups[group].aggregates.push(id);
                found.end.retain(|node| *node != id);
                of_rows.then_some(Stage::After)
            }
            // It is walked too: what reads its key is.
            NodeKind::Struct { .. } if list_depth(plan.ty(id)) == 1 => {
                found.groups[group].nodes.push(id);
                found.end.push(id);
                Some(Stage::Carrier(group))
            }
            _ => {
                let same = |node: &NodeId| stages.contains_key(node) && !is(node, Stage::Fixed);
                let fits = acts_per_row(plan, id, &same, &same) && list_depth(plan.ty(id)) >= 2;
                found.groups[group].nodes.push(id);
                fits.then_some(Stage::Members(group))
            }
        };
    }

    // The groups, their keys and whether they are there.
    if reads(|stage| matches!(stage, Stage::Group(_) | Stage::Carrier(_))) {
        return match plan.kind(id) {
            NodeKind::FieldAccess {
                producer,
                field_name,
            } => match stages.get(producer) {
                Some(&Stage::Group(group)) if field_name == "key" => {
                    found.groups[group].nodes.push(id);
                    found.end.push(id);
                    Some(Stage::Key(group))
                }
                Some(&Stage::Group(group)) if field_name == "value" => {
                    found.groups[group].nodes.push(id);
                    found.groups[group].values.push(id);
                    Some(Stage::Members(group))
                }
                // A field of a carrier is what its struct was given.
                Some(&Stage::Carrier(group)) => {
                    let NodeKind::Struct { fields } = plan.kind(*producer) else {
                        return None;
                    };
                    let (_, field) = fields.iter().find(|(name, _)| name == field_name)?;
                    match stages.get(field) {
                        Some(Stage::Key(_)) => {
                            found.groups[group].nodes.push(id);
                            found.end.push(id);
                            Some(Stage::Key(group))
                        }
                        Some(Stage::Members(_)) => {
                            found.groups[group].nodes.push(id);
                            Some(Stage::Members(group))
                        }
                        _ => None,
                    }
                }
                _ => None,
            },
            NodeKind::Projection { input, value, .. } => {
                let grouped =
                    matches!(stages.get(input), Some(Stage::Group(_) | Stage::Carrier(_)));
                let made = matches!(
                    stages.get(value),
                    Some(Stage::After | Stage::Key(_) | Stage::Fixed)
                );
                // The groups are only asked whether they are there.
                let there = grouped && !is_optional_at(plan.ty(*input), 1);
                found.end.push(id);
                (there && made).then_some(Stage::After)
            }
            _ => None,
        };
    }

    // Rows of the source.
    if reads(|stage| *stage == Stage::Rows) {
        if children
            .iter()
            .any(|stage| !matches!(stage, Stage::Rows | Stage::Fixed))
        {
            return None;
        }
        let batched = |node: &NodeId| is(node, Stage::Rows);
        let varies = |node: &NodeId| stages.get(node).is_some_and(|s| *s != Stage::Fixed);
        return match plan.kind(id) {
            NodeKind::Aggregate { operand, .. }
                if plan.context_depth(id) == 0 && list_depth(plan.ty(id)) == 0 =>
            {
                found.folds.push(id);
                (folds(plan, id) && batched(operand)).then_some(Stage::After)
            }
            NodeKind::GroupBy { input, key }
                if list_depth(plan.ty(id)) == 1 && batched(input) && batched(key) =>
            {
                found.groups.push(AppendingGroup {
                    node: id,
                    nodes: Vec::new(),
                    aggregates: Vec::new(),
                    values: Vec::new(),
                });
                Some(Stage::Group(found.groups.len() - 1))
            }
            _ => {
                found.rows.push(id);
                acts_per_row(plan, id, &batched, &varies).then_some(Stage::Rows)
            }
        };
    }

    // What is made of folds and keys runs after.
    found.end.push(id);
    match plan.kind(id) {
        NodeKind::FieldAccess { producer, .. } => match stages.get(producer) {
            Some(&Stage::Key(group)) => {
                found.groups[group].nodes.push(id);
                Some(Stage::Key(group))
            }
            _ => Some(Stage::After),
        },
        _ => Some(Stage::After),
    }
}

/// How one view takes rows that come.
pub(super) struct Bulk {
    /// The source whose rows they are.
    pub source: usize,
    pub plan: Appending,
    /// The values of the nodes that no row changes.
    fixed: Vec<(NodeId, Value)>,
    /// Whether the result is the rows themselves, as nodes make them.
    pub gives_rows: bool,
    pub root: NodeId,
}

/// Rows that came, each at its place.
#[derive(Default)]
pub(super) struct Came {
    pub places: Vec<Key>,
    pub rows: Vec<Value>,
}

/// One group of the rows that came.
pub(super) struct Batched {
    pub key: Value,
    /// The places of its rows.
    pub places: Vec<Key>,
}

/// Per node made of a group's rows, the places of each group's.
pub(super) type Members = HashMap<NodeId, Vec<Vec<Key>>>;

/// What the nodes give for the rows that came.
pub(super) struct Computed {
    pub values: Vec<Option<Value>>,
    /// The places of the rows of each node that is a list of them.
    pub places: Vec<Option<Arc<Vec<Key>>>>,
    /// The groups of each of the plan's groups, in the executor's order.
    pub groups: Vec<Vec<Batched>>,
    /// The places of the members of each node made of a group's rows, group
    /// by group.
    pub members: Members,
}

impl Bulk {
    /// How rows that come are taken, if the plan allows: one source changes,
    /// by rows that only come, nothing looks up a row of it again, and every
    /// node that keeps something of them takes columns.
    #[allow(clippy::too_many_arguments)]
    pub fn find(
        plan: &Plan,
        root: NodeId,
        catalog: &SchemaCatalog,
        order: &[NodeId],
        rules: &Rules,
        reads: &Reads,
        sources: &[SourceState],
        motions: &[Motion],
    ) -> Option<Bulk> {
        // One source changes, and its rows are not kept.
        let mut changing = (0..sources.len()).filter(|&i| sources[i].motion.changes());
        let source = changing.next()?;
        if changing.next().is_some() || !sources[source].drops {
            return None;
        }
        let drivers: Vec<NodeId> = order
            .iter()
            .copied()
            .filter(|node| reads.sources.get(node).is_some_and(|id| id.0 == source))
            .collect();
        // A list that is there: a null one has no rows to add to.
        let scans = drivers.iter().all(|&node| {
            let list = matches!(plan.ty(node).kind, Kind::List(_)) && !plan.ty(node).optional;
            matches!(plan.kind(node), NodeKind::Scan { .. }) && list
        });
        if !scans {
            return None;
        }
        let appending = classify(plan, root, order, &drivers)?;

        // What is computed per row: nothing that reads a target or a link, as
        // each batch would read it whole.
        let per_row = appending.rows.iter().chain(&appending.fixed);
        let grouped = appending.groups.iter().flat_map(|group| &group.nodes);
        for &node in per_row.chain(grouped) {
            let allowed = !matches!(
                plan.kind(node),
                NodeKind::Match { .. }
                    | NodeKind::Link { .. }
                    | NodeKind::Lookup(_)
                    | NodeKind::Flatten { .. }
                    | NodeKind::Recurse { .. }
            );
            // A node taken per row keeps nothing that rows add to.
            let keeps = order.contains(&node) && rules.get(node).keeping().is_some();
            if !allowed || keeps {
                return None;
            }
        }
        if appending
            .fixed
            .iter()
            .any(|node| motions[node.index()].changes())
        {
            return None;
        }

        // The rules that keep take columns.
        let takes = |node: &NodeId| order.contains(node) && rules.get(*node).takes_columns();
        if !appending.folds.iter().all(takes) {
            return None;
        }
        for group in &appending.groups {
            if !takes(&group.node) || !group.aggregates.iter().all(takes) {
                return None;
            }
        }

        let gives_rows = drivers.contains(&root) || appending.rows.contains(&root);
        if gives_rows {
            let list = matches!(plan.ty(root).kind, Kind::List(_));
            if !list || plan.ty(root).optional {
                return None;
            }
        }

        // What no row changes is computed once.
        let executor = Executor::new(catalog);
        let mut values: Vec<Option<Value>> = vec![None; plan.len()];
        let mut fixed = Vec::new();
        for &node in &appending.fixed {
            let value = match reads.sources.get(&node) {
                Some(_) => return None,
                None => executor.eval(plan, node, &values).ok()?,
            };
            values[node.index()] = Some(value.clone());
            fixed.push((node, value));
        }

        Some(Bulk {
            source,
            plan: appending,
            fixed,
            gives_rows,
            root,
        })
    }

    /// The nodes that rows are taken through: no error may be in one when
    /// more are.
    pub fn taken(&self) -> impl Iterator<Item = NodeId> + '_ {
        let grouped = self.plan.groups.iter();
        let grouped = grouped.flat_map(|group| std::iter::once(&group.node).chain(&group.nodes));
        self.plan.rows.iter().chain(grouped).copied()
    }

    /// The rows that `changes` bring, if they bring nothing but rows that
    /// come; else the changes as they were.
    pub fn came(
        &self,
        changes: Vec<(usize, SourceChange)>,
        first: bool,
    ) -> Result<Came, Vec<(usize, SourceChange)>> {
        let only_rows = changes.iter().all(|(source, change)| {
            let ours = *source == self.source;
            ours && match change {
                SourceChange::Table(TableChange::Append { .. }) => true,
                // Where a followed source starts from no rows.
                SourceChange::Table(TableChange::Rows(rows)) => rows.is_empty(),
                SourceChange::Value(Held::List(rows)) => {
                    first && rows.iter().all(|(id, place, _)| id == place)
                }
                SourceChange::Change(Change::List(list)) => list
                    .entries()
                    .iter()
                    .all(|(_, entry)| matches!(entry, Entry::Insert { place: None, .. })),
                _ => false,
            }
        });
        // One row costs less walked, except into a group.
        let count: usize = changes.iter().map(|(_, change)| count(change)).sum();
        let walked = count == 1 && !first && self.plan.groups.is_empty();
        // With nothing given at the start, the walk reads the source.
        let unread = first && changes.is_empty();
        if !only_rows || walked || unread {
            return Err(changes);
        }
        let mut came = Came::default();
        for (_, change) in changes {
            match change {
                SourceChange::Table(TableChange::Append { rows, .. }) => {
                    for (place, row) in rows {
                        came.places.push(place);
                        came.rows.push(row);
                    }
                }
                SourceChange::Value(Held::List(rows)) => {
                    for (_, place, row) in rows.iter() {
                        came.places.push(place);
                        came.rows.push(row.to_value());
                    }
                }
                SourceChange::Change(Change::List(list)) => {
                    for (place, entry) in list.into_entries() {
                        if let Entry::Insert { value, .. } = entry {
                            came.places.push(place);
                            came.rows.push(value.to_value());
                        }
                    }
                }
                _ => {}
            }
        }
        // A group's place and key are those of its first member by place,
        // and rows of several partitions come in another order.
        if !self.plan.groups.is_empty() && !came.places.is_sorted() {
            let mut rows: Vec<(Key, Value)> = came.places.into_iter().zip(came.rows).collect();
            rows.sort_by(|a, b| a.0.cmp(&b.0));
            (came.places, came.rows) = rows.into_iter().unzip();
        }
        Ok(came)
    }

    /// What the nodes give for `came`; `came` back where one of them gives an
    /// error value, which the rules' error tables are for.
    pub fn compute(
        &self,
        plan: &Plan,
        catalog: &SchemaCatalog,
        came: Came,
    ) -> Result<Computed, Came> {
        let executor = Executor::new(catalog);
        let mut values: Vec<Option<Value>> = vec![None; plan.len()];
        let mut places: Vec<Option<Arc<Vec<Key>>>> = vec![None; plan.len()];
        for (node, value) in &self.fixed {
            values[node.index()] = Some(value.clone());
        }

        // The new rows are what the source's nodes hold.
        let all = Arc::new(came.places);
        let (last, others) = self.plan.drivers.split_last().expect("a driver");
        let rows = Value::List(came.rows);
        for node in others {
            values[node.index()] = Some(rows.clone());
            places[node.index()] = Some(all.clone());
        }
        values[last.index()] = Some(rows);
        places[last.index()] = Some(all.clone());

        match self.evaluate(plan, &executor, &mut values, &mut places) {
            Some((groups, members)) => Ok(Computed {
                values,
                places,
                groups,
                members,
            }),
            None => {
                let Some(Value::List(rows)) = values[last.index()].take() else {
                    panic!("the new rows are a list");
                };
                places.clear();
                let places = Arc::unwrap_or_clone(all);
                Err(Came { places, rows })
            }
        }
    }

    /// Fills in the values and places of the nodes past the drivers, and gives
    /// each group's rows; None on an error value.
    fn evaluate(
        &self,
        plan: &Plan,
        executor: &Executor,
        values: &mut [Option<Value>],
        places: &mut [Option<Arc<Vec<Key>>>],
    ) -> Option<(Vec<Vec<Batched>>, Members)> {
        // Each node from its inputs, a filter keeping the places it keeps.
        for &node in &self.plan.rows {
            let value = executor.eval(plan, node, values).ok()?;
            if matches!(value, Value::Error(_)) {
                return None;
            }
            let from = slots(plan.kind(node))
                .iter()
                .find_map(|slot| places[slot.child.index()].clone())?;
            places[node.index()] = Some(match plan.kind(node) {
                NodeKind::Filter { predicate, .. } if list_depth(plan.ty(*predicate)) == 1 => {
                    let Some(Value::List(keeps)) = &values[predicate.index()] else {
                        return None;
                    };
                    let kept = from.iter().zip(keeps);
                    let kept = kept.filter(|(_, keep)| **keep == Value::Bool(true));
                    Arc::new(kept.map(|(place, _)| place.clone()).collect())
                }
                _ => from,
            });
            values[node.index()] = Some(value);
        }

        // Each group of the rows, and what is made of each.
        let mut groups = Vec::new();
        let mut members = Members::new();
        for group in &self.plan.groups {
            let NodeKind::GroupBy { input, key } = plan.kind(group.node) else {
                return None;
            };
            let Some(Value::List(keys)) = &values[key.index()] else {
                return None;
            };
            let at = places[input.index()].clone()?;
            let mut index: HashMap<ValueKey, usize> = HashMap::new();
            let mut batched: Vec<Batched> = Vec::new();
            for (key, place) in keys.iter().zip(at.iter()) {
                if first_error(key).is_some() {
                    return None;
                }
                let found = *index.entry(ValueKey::exact(key)).or_insert_with(|| {
                    batched.push(Batched {
                        key: key.clone(),
                        places: Vec::new(),
                    });
                    batched.len() - 1
                });
                batched[found].places.push(place.clone());
            }
            for &node in std::iter::once(&group.node).chain(&group.nodes) {
                let value = executor.eval(plan, node, values).ok()?;
                if matches!(value, Value::Error(_)) {
                    return None;
                }
                values[node.index()] = Some(value);
            }

            // Which rows of each group each node of them has: a filter
            // keeps some.
            for &node in &group.nodes {
                if group.values.contains(&node) {
                    let places = batched.iter().map(|batch| batch.places.clone());
                    members.insert(node, places.collect());
                    continue;
                }
                let slots = slots(plan.kind(node));
                let from = slots.iter().find_map(|slot| members.get(&slot.child));
                let Some(mut from) = from.cloned() else {
                    continue;
                };
                if let NodeKind::Filter { predicate, .. } = plan.kind(node) {
                    if list_depth(plan.ty(*predicate)) == 2 {
                        let Some(Value::List(keeps)) = &values[predicate.index()] else {
                            return None;
                        };
                        for (places, keeps) in from.iter_mut().zip(keeps) {
                            let Value::List(keeps) = keeps else {
                                return None;
                            };
                            let mut kept = keeps.iter();
                            places.retain(|_| kept.next() == Some(&Value::Bool(true)));
                        }
                    }
                }
                members.insert(node, from);
            }
            groups.push(batched);
        }

        // No error value goes into a rule or the result.
        let operands = self
            .plan
            .folds
            .iter()
            .chain(self.plan.groups.iter().flat_map(|group| &group.aggregates));
        let operands = operands.map(|&node| slots(plan.kind(node))[0].child);
        for node in operands {
            if values[node.index()]
                .as_ref()
                .and_then(first_error)
                .is_some()
            {
                return None;
            }
        }
        if self.gives_rows {
            let root = values[self.root.index()].as_ref();
            if root.and_then(first_error).is_some() {
                return None;
            }
        }
        Some((groups, members))
    }

    /// Hands the folds and the groups their columns; gives what rows did to
    /// each group.
    pub fn keep(&self, plan: &Plan, rules: &Rules, computed: &Computed) -> Vec<Vec<Grouped>> {
        let value = |node: NodeId| computed.values[node.index()].as_ref().expect("computed");
        let list = |value: &Value| match value {
            Value::List(items) => items.clone(),
            other => panic!("a column is {other:?}"),
        };
        for &fold in &self.plan.folds {
            let operand = slots(plan.kind(fold))[0].child;
            let places = computed.places[operand.index()].as_ref().expect("places");
            let Value::List(elements) = value(operand) else {
                panic!("an aggregate of a value that is not a list");
            };
            rules.get(fold).append(&[], places, elements);
        }

        let mut grouped = Vec::new();
        for (group, batched) in self.plan.groups.iter().zip(&computed.groups) {
            let keys = batched
                .iter()
                .map(|group| (group.key.clone(), group.places[0].clone()));
            let came = rules.get(group.node).append_groups(keys.collect());
            for &aggregate in &group.aggregates {
                let operand = slots(plan.kind(aggregate))[0].child;
                let columns = list(value(operand));
                let kept = computed.members.get(&operand);
                for (at, ((came, batch), column)) in
                    came.iter().zip(batched).zip(&columns).enumerate()
                {
                    let Value::List(elements) = column else {
                        panic!("a group's values are {column:?}");
                    };
                    let row = std::slice::from_ref(&came.group);
                    let places = kept.map_or(&batch.places, |kept| &kept[at]);
                    rules.get(aggregate).append(row, places, elements);
                }
            }
            grouped.push(came);
        }
        grouped
    }
}

/// About how many rows a change that only brings rows has.
fn count(change: &SourceChange) -> usize {
    match change {
        SourceChange::Table(TableChange::Append { rows, .. }) => rows.len(),
        SourceChange::Change(Change::List(list)) => list.entries().len(),
        SourceChange::Value(Held::List(rows)) => rows.len(),
        _ => 0,
    }
}
