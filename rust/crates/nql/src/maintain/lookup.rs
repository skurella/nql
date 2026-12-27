//! A node's value at any path, before and after a step.
//!
//! A path is a list of [`Step`]s into the value: ids at its lists, fields at
//! its structs. Its first `depth` steps are the ids of the row of `K`, where
//! `depth` is the rule's. A rule that only shows another node's value says so
//! with [`Forward`], so that one element or field is read without building
//! the rest.

use std::cell::RefCell;
use std::collections::HashMap;

use super::rules::{At, Forward, Rule, Rules};
use super::sources::{SourceId, SourceState};
use super::tables::When;
use crate::change::{Held, Key, Rows, Step};
use crate::error::ExecutionError;
use crate::exec::Executor;
use crate::plan::catalog::SchemaCatalog;
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::types::value::Value;

/// A node at a path above its rows, before or after.
type PathKey = (NodeId, When, Vec<Step>);
/// A row of a node, before or after.
type RowKey = (NodeId, When, Vec<Key>);

/// The lookups of one step, with what they have computed.
pub(crate) struct Look<'a> {
    pub plan: &'a Plan,
    pub catalog: &'a SchemaCatalog,
    rules: &'a Rules,
    sources: &'a [SourceState],
    /// Each row's value of a node that computes it.
    memo: RefCell<HashMap<RowKey, Held>>,
    /// Whether the inputs of a node that skips absent ones are, at a row.
    absences: RefCell<HashMap<RowKey, Option<Value>>>,
    /// What `above_absence` found, so that a node reached on many ways is
    /// asked once.
    above: RefCell<HashMap<PathKey, Option<Value>>>,
    /// Nodes' whole values that were made from whole values.
    whole: RefCell<HashMap<(NodeId, When), Held>>,
    /// The first read that failed.
    pub failure: RefCell<Option<ExecutionError>>,
}

/// The path of the row of `K` `ids`.
pub(crate) fn way(ids: &[Key]) -> Vec<Step> {
    ids.iter().cloned().map(Step::Id).collect()
}

/// `path`, then `more`.
pub(crate) fn extend(path: &[Step], more: &[Step]) -> Vec<Step> {
    path.iter().chain(more).cloned().collect()
}

/// A list of elements of an id, a place and a value, in place order; where
/// those are the indexes, in the cheaper form.
pub(crate) fn rows(elements: Vec<(Key, Key, Held)>) -> Rows {
    let indexed = elements
        .iter()
        .enumerate()
        .all(|(index, (id, place, _))| id == place && id.as_index() == Some(index));
    match indexed {
        true => Rows::from_items(elements.into_iter().map(|(_, _, value)| value).collect()),
        false => Rows::from_keyed(elements),
    }
}

/// The null or the error a value is, if it is one.
pub(crate) fn absence(value: &Held) -> Option<Value> {
    match value {
        Held::Value(value @ (Value::Null | Value::Error(_))) => Some(value.clone()),
        _ => None,
    }
}

/// What is at `path` in `value`; a null or an error on the way is itself.
/// Panics on an id that is not there.
pub(crate) fn navigate<'v>(value: &'v Held, path: &[Step]) -> &'v Held {
    let Some((step, rest)) = path.split_first() else {
        return value;
    };
    if absence(value).is_some() {
        return value;
    }
    let next = match (step, value) {
        (Step::Field(index), _) => value.field(*index as usize),
        (Step::Id(id), Held::List(rows)) => rows
            .get(id)
            .unwrap_or_else(|| panic!("no element {id} in {rows:?}")),
        (step, value) => panic!("no {step:?} in {value:?}"),
    };
    navigate(next, rest)
}

/// Where a lookup of a node at a path goes.
pub(crate) enum Resolved<'r> {
    /// Above the rows of `K`.
    Above,
    /// A row whose inputs are a null or an error.
    Absent(Value),
    Forwarded(Forward),
    /// The node computes it: the rule, the row and the path inside its value.
    Own(&'r dyn Rule, Vec<Key>, Vec<Step>),
}

impl<'a> Look<'a> {
    pub fn new(
        plan: &'a Plan,
        catalog: &'a SchemaCatalog,
        rules: &'a Rules,
        sources: &'a [SourceState],
    ) -> Look<'a> {
        Look {
            plan,
            catalog,
            rules,
            sources,
            memo: RefCell::default(),
            absences: RefCell::default(),
            above: RefCell::default(),
            whole: RefCell::default(),
            failure: RefCell::default(),
        }
    }

    pub fn rule(&self, node: NodeId) -> &'a dyn Rule {
        self.rules.get(node)
    }

    /// A source's whole value.
    pub fn source(&self, source: SourceId, when: When) -> &'a Held {
        let state = &self.sources[source.0];
        match when {
            When::Before => &state.before,
            When::After => &state.value,
        }
    }

    pub fn source_change(&self, source: SourceId) -> Option<&'a crate::change::Change> {
        self.sources[source.0].change.as_ref()
    }

    pub fn resolve(&self, node: NodeId, path: &[Step], when: When) -> Resolved<'a> {
        let rule = self.rule(node);
        let depth = rule.depth();
        if path.len() < depth {
            return Resolved::Above;
        }
        let row: Vec<Key> = path[..depth]
            .iter()
            .map(|step| match step {
                Step::Id(id) => id.clone(),
                other => panic!("a row of K is reached by ids, not {other:?}"),
            })
            .collect();
        if rule.skips_absent() {
            if let Some(value) = self.row_absence(node, rule, &row, &path[..depth], when) {
                return Resolved::Absent(value);
            }
        }
        let rest = path[depth..].to_vec();
        let at = At { node, row: &row };
        match rule.forward(at, &rest, self, when) {
            Some(forward) => Resolved::Forwarded(forward),
            None => Resolved::Own(rule, row, rest),
        }
    }

    /// What a rule's inputs make it at a path above its rows, the outer ones
    /// among them where the path is above their rows too.
    pub fn above_absence(
        &self,
        node: NodeId,
        rule: &dyn Rule,
        path: &[Step],
        when: When,
    ) -> Option<Value> {
        let key = (node, when, path.to_vec());
        if let Some(value) = self.above.borrow().get(&key) {
            return value.clone();
        }
        let mut inputs = rule.inputs().to_vec();
        if let Some((depth, outer)) = rule.outer() {
            if path.len() < depth {
                inputs.extend_from_slice(outer);
            }
        }
        let value = self.combined_absence(&inputs, path, when);
        self.above.borrow_mut().insert(key, value.clone());
        value
    }

    /// `combined_absence` of a rule's inputs at a row, found once per step.
    fn row_absence(
        &self,
        node: NodeId,
        rule: &dyn Rule,
        row: &[Key],
        path: &[Step],
        when: When,
    ) -> Option<Value> {
        let key = (node, when, row.to_vec());
        if let Some(value) = self.absences.borrow().get(&key) {
            return value.clone();
        }
        let value = self.combined_absence(rule.inputs(), path, when);
        self.absences.borrow_mut().insert(key, value.clone());
        value
    }

    /// What `inputs` at `path` make a node that needs all of them: the first
    /// error among them, else a null, as `apply_per_row` does.
    pub fn combined_absence(&self, inputs: &[NodeId], path: &[Step], when: When) -> Option<Value> {
        let mut null = None;
        for &input in inputs {
            match self.absent(input, path, when) {
                Some(Value::Null) => null = Some(Value::Null),
                Some(error) => return Some(error),
                None => {}
            }
        }
        null
    }

    /// The null or the error the node is at `path`, without building it.
    pub fn absent(&self, node: NodeId, path: &[Step], when: When) -> Option<Value> {
        match self.resolve(node, path, when) {
            Resolved::Above => self.above_absence(node, self.rule(node), path, when),
            Resolved::Absent(value) => Some(value),
            Resolved::Forwarded(Forward::Value(to, path) | Forward::Shape(to, path)) => {
                self.absent(to, &path, when)
            }
            Resolved::Own(rule, row, rest) => {
                rule.absent(At { node, row: &row }, &rest, self, when)
            }
        }
    }

    /// The node's value at `path`.
    pub fn get(&self, node: NodeId, path: &[Step], when: When) -> Held {
        let whole = self.whole.borrow().get(&(node, when)).cloned();
        if let Some(whole) = whole {
            return navigate(&whole, path).clone();
        }
        let value = self.compute(node, path, when);
        if path.is_empty() {
            self.whole.borrow_mut().insert((node, when), value.clone());
        }
        value
    }

    /// The value made from the inputs' whole values at `path`, where the node
    /// is a columnar one and `path` is above its rows.
    fn columns(&self, rule: &dyn Rule, path: &[Step], when: When) -> Held {
        let inputs = rule.inputs().iter();
        let values = inputs.map(|&input| self.get(input, path, when)).collect();
        rule.columns(values, rule.depth() - path.len(), self, when)
    }

    fn compute(&self, node: NodeId, path: &[Step], when: When) -> Held {
        match self.resolve(node, path, when) {
            Resolved::Above => {
                let rule = self.rule(node);
                if rule.columnar() {
                    return self.columns(rule, path, when);
                }
                match self.above_absence(node, rule, path, when) {
                    Some(value) => Held::Value(value),
                    None => self.list(node, path, rule.inputs()[0], path, when),
                }
            }
            Resolved::Absent(value) => Held::Value(value),
            Resolved::Forwarded(Forward::Value(to, path)) => self.get(to, &path, when),
            // The rows of a lift of a whole value.
            Resolved::Forwarded(Forward::Shape(..))
                if path.len() == self.rule(node).depth() && self.rule(node).columnar() =>
            {
                self.columns(self.rule(node), path, when)
            }
            Resolved::Forwarded(Forward::Shape(to, shape)) => match self.absent(to, &shape, when) {
                Some(value) => Held::Value(value),
                None => self.list(node, path, to, &shape, when),
            },
            Resolved::Own(rule, row, rest) => rule.part(At { node, row: &row }, &rest, self, when),
        }
    }

    /// The list of `node` at `path`, whose ids and places are those of the
    /// list of `shape` at `of`.
    fn list(&self, node: NodeId, path: &[Step], shape: NodeId, of: &[Step], when: When) -> Held {
        let elements = self.ids(shape, of, when).into_iter().map(|(id, place)| {
            let value = self.get(node, &extend(path, &[Step::Id(id.clone())]), when);
            (id, place, value)
        });
        Held::List(rows(elements.collect()))
    }

    /// The ids and places of the list at `path`, which is one, in place order.
    pub fn ids(&self, node: NodeId, path: &[Step], when: When) -> Vec<(Key, Key)> {
        match self.resolve(node, path, when) {
            Resolved::Above => self.ids(self.rule(node).inputs()[0], path, when),
            Resolved::Forwarded(Forward::Value(to, path) | Forward::Shape(to, path)) => {
                self.ids(to, &path, when)
            }
            Resolved::Own(rule, row, rest) => rule.ids(At { node, row: &row }, &rest, self, when),
            Resolved::Absent(value) => panic!("the ids of {value:?}"),
        }
    }

    /// Where the element `id` of the list at `path` is, or None where it is
    /// not there. The list's own path must be there.
    pub fn place(&self, node: NodeId, path: &[Step], id: &Key, when: When) -> Option<Key> {
        let with_id = |path: &[Step]| extend(path, &[Step::Id(id.clone())]);
        match self.resolve(node, path, when) {
            Resolved::Above => self.place(self.rule(node).inputs()[0], path, id, when),
            Resolved::Absent(_) => None,
            Resolved::Forwarded(Forward::Value(to, path) | Forward::Shape(to, path)) => {
                self.place(to, &path, id, when)
            }
            Resolved::Own(rule, row, rest) => {
                debug_assert!(with_id(path).len() > row.len());
                rule.place(At { node, row: &row }, &rest, id, self, when)
            }
        }
    }

    /// The value a rule computes for a row of `K`, computed once per step.
    pub fn row<R: Rule + ?Sized>(&self, rule: &R, at: At, when: When) -> Held {
        if !rule.memoized() {
            return rule.value(at, self, when);
        }
        let key = (at.node, when, at.row.to_vec());
        if let Some(value) = self.memo.borrow().get(&key) {
            return value.clone();
        }
        let value = rule.value(at, self, when);
        self.memo.borrow_mut().insert(key, value.clone());
        value
    }

    /// The executor's value of one node, not a lifted or a placeholder one,
    /// on `inputs`: each a node it reads and that node's value at one row of
    /// `K`, `depth` axes in. `sources` are read as they are `when`.
    pub fn evaluate(
        &self,
        node: NodeId,
        depth: usize,
        inputs: &[(NodeId, Value)],
        sources: &[SourceId],
        when: When,
    ) -> Value {
        // The row's values, inside lists of that one row.
        let mut values: Vec<Option<Value>> = vec![None; self.plan.len()];
        for (input, value) in inputs {
            let wrapped = (0..depth).fold(value.clone(), |value, _| Value::List(vec![value]));
            values[input.index()] = Some(wrapped);
        }
        let result = match self.plan.kind(node) {
            NodeKind::Recurse { .. } => {
                let known = inputs.iter().cloned().collect();
                let executor = self.executor(sources, when).with_known(known);
                executor
                    .values(self.plan, node)
                    .map(|mut values| values[node.index()].take().expect("evaluated"))
            }
            _ => Executor::new(self.catalog).eval(self.plan, node, &values),
        };
        let result = result.unwrap_or_else(|error| {
            let message = error.0.clone();
            self.failure.borrow_mut().get_or_insert(error);
            return_error(message)
        });
        (0..depth).fold(result, |value, _| match value {
            Value::List(mut items) if items.len() == 1 => items.pop().expect("one row"),
            Value::Error(message) => Value::Error(message),
            other => panic!("one row gave {other:?}"),
        })
    }

    /// An executor that reads `sources` as they are `when`.
    fn executor(&self, sources: &[SourceId], when: When) -> Executor<'a> {
        sources
            .iter()
            .fold(Executor::new(self.catalog), |executor, &source| {
                self.sources[source.0].given(executor, self.source(source, when))
            })
    }
}

fn return_error(message: String) -> Value {
    Value::Error(message.into())
}
