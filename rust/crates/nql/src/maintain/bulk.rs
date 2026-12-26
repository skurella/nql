//! Rows that only came to a source, taken as columns: the nodes that act on
//! each row by itself are evaluated by the executor on the new rows alone, and
//! what they give is handed to the rules that keep something. No walk and no
//! lookup of a row. The nodes after those are walked as ever.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::motion::Motion;
use super::rules::{Grouped, Reads, Rules};
use super::sources::{SourceChange, SourceState};
use crate::change::{Change, Entry, Held, Key};
use crate::exec::stream::{appending, Appending};
use crate::exec::{first_error, Executor};
use crate::package::TableChange;
use crate::plan::catalog::SchemaCatalog;
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::plan::slots::slots;
use crate::types::element::Kind;
use crate::types::ty::list_depth;
use crate::types::value::{Value, ValueKey};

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

/// What the nodes give for the rows that came.
pub(super) struct Computed {
    pub values: Vec<Option<Value>>,
    /// The places of the rows of each node that is a list of them.
    pub places: Vec<Option<Arc<Vec<Key>>>>,
    /// The groups of each of the plan's groups, in the executor's order.
    pub groups: Vec<Vec<Batched>>,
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
        let key = reads.sources.iter().find_map(|(&node, id)| {
            let NodeKind::Scan { key, .. } = plan.kind(node) else {
                return None;
            };
            (id.0 == source).then_some(key)
        })?;
        let appending = appending(catalog, plan, root, key)?;

        // What is computed per row: nothing that reads a target or a link, as
        // each batch would read it whole.
        let drivers: HashSet<NodeId> = appending.drivers.iter().copied().collect();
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
                    | NodeKind::Dynamic(_)
            );
            if !allowed {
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

        // What runs after reads no row: a group gives it its keys only.
        let mut rows: HashSet<NodeId> = drivers.clone();
        rows.extend(&appending.rows);
        let ends: HashSet<NodeId> = appending.end.iter().copied().collect();
        for group in &appending.groups {
            let only = group.nodes.iter().filter(|node| !ends.contains(node));
            rows.extend(only);
        }
        for &node in &appending.end {
            if rules.get(node).inputs().iter().any(|i| rows.contains(i)) {
                return None;
            }
        }
        let gives_rows = rows.contains(&root);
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
        if !only_rows {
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
            Some(groups) => Ok(Computed {
                values,
                places,
                groups,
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
    ) -> Option<Vec<Vec<Batched>>> {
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
        Some(groups)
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
                for ((came, batch), column) in came.iter().zip(batched).zip(&columns) {
                    let Value::List(elements) = column else {
                        panic!("a group's values are {column:?}");
                    };
                    let row = std::slice::from_ref(&came.group);
                    // A filter inside the group gives fewer than its rows.
                    let places = &batch.places[..elements.len().min(batch.places.len())];
                    rules.get(aggregate).append(row, places, elements);
                }
            }
            grouped.push(came);
        }
        grouped
    }
}
