//! Running `recurse`: its step is a plan over a placeholder, the frontier,
//! evaluated once per level for all rows together.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::{apply_per_row, first_error, Executor};
use crate::error::ExecutionError;
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::plan::slots::{post_order, slots};
use crate::types::value::{Value, ValueKey};

/// The most levels, and elements in one row's result, before a traversal that
/// does not end is stopped.
const MAX_LEVELS: i64 = 10_000;
const MAX_ELEMENTS: usize = 1_000_000;

/// For each node, the placeholders it needs a value for.
pub type Placeholders = HashMap<NodeId, HashSet<NodeId>>;

/// The placeholders each of `nodes`, in id order, needs: empty for a plan
/// without any.
pub fn placeholders(plan: &Plan, nodes: &[NodeId]) -> Placeholders {
    let mut needed = Placeholders::new();
    let is_placeholder = |id: &NodeId| matches!(plan.kind(*id), NodeKind::Placeholder);
    if !nodes.iter().any(is_placeholder) {
        return needed;
    }
    for &id in nodes {
        let mut own: HashSet<NodeId> = HashSet::new();
        if is_placeholder(&id) {
            own.insert(id);
        }
        for slot in slots(plan.kind(id)) {
            if let Some(child) = needed.get(&slot.child) {
                own.extend(child);
            }
        }
        // A recurse gives its own placeholders their values.
        if let NodeKind::Recurse {
            frontier,
            candidates,
            ..
        } = plan.kind(id)
        {
            own.remove(frontier);
            own.remove(candidates);
        }
        needed.insert(id, own);
    }
    needed
}

/// The nodes of the body `root` to evaluate each time `placeholder` is given
/// a value: those that need it, and no placeholder without a value.
fn body(
    plan: &Plan,
    root: NodeId,
    placeholder: NodeId,
    values: &[Option<Value>],
    needed: &Placeholders,
) -> Vec<NodeId> {
    let mut nodes = post_order(plan, root);
    nodes.sort_unstable();
    nodes.retain(|id| {
        let Some(own) = needed.get(id) else {
            return false;
        };
        *id != placeholder
            && own.contains(&placeholder)
            && own
                .iter()
                .all(|other| *other == placeholder || values[other.index()].is_some())
    });
    nodes
}

/// The traversal of one row of the context.
#[derive(Default)]
struct Row {
    found: Vec<Value>,
    seen: HashSet<ValueKey>,
    /// The elements found at the last level.
    frontier: Vec<Value>,
    max_depth: Option<i64>,
    /// What the row's result is instead of a list: an error value or null.
    failed: Option<Value>,
}

impl Row {
    fn fail(&mut self, error: Value) {
        self.failed.get_or_insert(error);
        self.frontier.clear();
    }

    /// Adds each of `candidates` not seen before, by its key.
    fn admit(&mut self, candidates: Vec<Value>, keys: &[Value]) {
        for (candidate, key) in candidates.into_iter().zip(keys) {
            if let Some(error) = first_error(key) {
                return self.fail(Value::Error(error.clone()));
            }
            if self.seen.insert(ValueKey::exact(key)) {
                self.found.push(candidate.clone());
                self.frontier.push(candidate);
            }
        }
        if self.found.len() > MAX_ELEMENTS {
            self.fail(Value::Error(Arc::from(
                "recurse did not finish: too many elements",
            )));
        }
    }
}

/// The values the rows of `shape` hold, `shape` being the context's lists
/// with a row's number at each row: an error or null above a row is that
/// row's.
fn per_row(shape: &Value, value: &Value, visit: &mut dyn FnMut(usize, &Value)) {
    match shape {
        Value::Int(row) => visit(*row as usize, value),
        Value::List(shapes) => match value {
            Value::List(values) => {
                for (shape, value) in shapes.iter().zip(values) {
                    per_row(shape, value, visit);
                }
            }
            failed => {
                for shape in shapes {
                    per_row(shape, failed, visit);
                }
            }
        },
        // A context row that is itself null or an error holds no rows.
        _ => {}
    }
}

/// The value with `row`'s at each row of `shape`.
fn shaped(shape: &Value, row: &dyn Fn(usize) -> Value) -> Value {
    match shape {
        Value::Int(number) => row(*number as usize),
        Value::List(items) => Value::List(items.iter().map(|item| shaped(item, row)).collect()),
        other => other.clone(),
    }
}

/// The present elements of a value that is an element, null, or lists of
/// them; Err for the first error value on the way.
fn elements_of(value: &Value, levels: usize, out: &mut Vec<Value>) -> Result<(), Value> {
    match value {
        Value::Error(_) => Err(value.clone()),
        Value::Null => Ok(()),
        Value::List(items) if levels > 0 => items
            .iter()
            .try_for_each(|item| elements_of(item, levels - 1, out)),
        present => {
            out.push(present.clone());
            Ok(())
        }
    }
}

impl Executor<'_> {
    /// The value of the recurse node `id`.
    pub(super) fn recurse(
        &self,
        plan: &Plan,
        id: NodeId,
        values: &mut [Option<Value>],
        needed: &Placeholders,
    ) -> Result<Value, ExecutionError> {
        let &NodeKind::Recurse {
            start,
            frontier,
            step,
            candidates,
            key,
            max_depth,
            depth,
        } = plan.kind(id)
        else {
            panic!("not a recurse node");
        };
        let value_of = |values: &[Option<Value>], node: NodeId| {
            values[node.index()]
                .clone()
                .expect("a child is evaluated before its parent")
        };
        let start_value = value_of(values, start);
        let start_levels = crate::types::ty::list_depth(plan.ty(start)) - depth;
        let step_levels = crate::types::ty::list_depth(plan.ty(step)) - depth;

        // One traversal per row of the context.
        let mut rows: Vec<Row> = Vec::new();
        let shape = apply_per_row(depth, &[&start_value], false, &mut |_| {
            rows.push(Row::default());
            Value::Int(rows.len() as i64 - 1)
        });
        if let Some(max_depth) = max_depth {
            per_row(
                &shape,
                &value_of(values, max_depth),
                &mut |row, max| match max {
                    Value::Int(max) => rows[row].max_depth = Some(*max),
                    failed => rows[row].fail(failed.clone()),
                },
            );
        }

        // The start's elements are the first level's candidates.
        let mut found: Vec<Vec<Value>> = vec![Vec::new(); rows.len()];
        per_row(&shape, &start_value, &mut |row, value| match value {
            Value::Null if start_levels > 0 => rows[row].fail(Value::Null),
            value => {
                if let Err(error) = elements_of(value, start_levels, &mut found[row]) {
                    rows[row].fail(error);
                }
            }
        });

        let key_body = key.map(|key| body(plan, key, candidates, values, needed));
        let step_body = body(plan, step, frontier, values, needed);
        let mut level = 0i64;
        loop {
            // Admit the level's candidates, by their keys.
            let keys = match (key, &key_body) {
                (Some(key), Some(nodes)) => {
                    let value = shaped(&shape, &|row| Value::List(found[row].clone()));
                    values[candidates.index()] = Some(value);
                    for &node in nodes {
                        self.eval_into(plan, node, values, needed)?;
                    }
                    Some(value_of(values, key))
                }
                _ => None,
            };
            match &keys {
                Some(keys) => per_row(&shape, keys, &mut |row, keys| {
                    let candidates = std::mem::take(&mut found[row]);
                    match keys {
                        Value::List(keys) => rows[row].admit(candidates, keys),
                        failed => rows[row].fail(failed.clone()),
                    }
                }),
                None => {
                    for (row, candidates) in rows.iter_mut().zip(&mut found) {
                        let candidates = std::mem::take(candidates);
                        let keys = candidates.clone();
                        row.admit(candidates, &keys);
                    }
                }
            }

            // The rows that go on.
            for row in &mut rows {
                if row.failed.is_some() || row.max_depth.is_some_and(|max| level >= max) {
                    row.frontier.clear();
                } else if level >= MAX_LEVELS && !row.frontier.is_empty() {
                    row.fail(Value::Error(Arc::from(
                        "recurse did not finish: too many levels",
                    )));
                }
            }
            if rows.iter().all(|row| row.frontier.is_empty()) {
                break;
            }

            // One step for the whole frontier.
            let value = shaped(&shape, &|row| Value::List(rows[row].frontier.clone()));
            values[frontier.index()] = Some(value);
            for &node in &step_body {
                self.eval_into(plan, node, values, needed)?;
            }
            let stepped = value_of(values, step);
            for row in &mut rows {
                row.frontier.clear();
            }
            per_row(&shape, &stepped, &mut |row, value| match value {
                Value::List(_) => {
                    if let Err(error) = elements_of(value, step_levels, &mut found[row]) {
                        rows[row].fail(error);
                    }
                }
                failed => rows[row].fail(failed.clone()),
            });
            level += 1;
        }

        // Leave no placeholder with a value for the body around this one.
        values[frontier.index()] = None;
        values[candidates.index()] = None;
        Ok(shaped(&shape, &|row| match &rows[row].failed {
            Some(failed) => failed.clone(),
            None => Value::List(rows[row].found.clone()),
        }))
    }
}
