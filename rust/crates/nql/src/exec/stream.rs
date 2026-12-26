//! Running a plan batch by batch, where its result's rows come from the rows
//! of one source through nodes that act on each row of it by itself. Only one
//! batch is held at a time, besides what a link's target or another source
//! needs. A final `count`, `sum`, `min`, `max`, `avg`, `any` or `all` folds
//! the batches. Any other plan runs whole and gives one batch.

use std::collections::HashSet;

use super::{first_error, post_order, slots, Executor};
use crate::error::ExecutionError;
use crate::package::{Batches, Request};
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::types::element::Kind;
use crate::types::ty::{element_kind, list_depth};
use crate::types::value::Value;

/// Which nodes a batch of the source goes through.
#[derive(Debug)]
struct Analysis {
    key: String,
    request: Request,
    /// The scans of that source, which each hold the batch.
    drivers: Vec<NodeId>,
    /// The nodes evaluated per batch, and those evaluated once, both in order.
    streamed: Vec<NodeId>,
    fixed: Vec<NodeId>,
    /// The final aggregate, which folds the batches.
    fold: Option<NodeId>,
}

fn analyze(executor: &Executor, plan: &Plan, root: NodeId) -> Option<Analysis> {
    let mut nodes = post_order(plan, root);
    nodes.sort_unstable();
    // Each source read as a list, in turn, as the one to stream.
    let mut tried: Vec<(&str, &Request)> = Vec::new();
    for &id in &nodes {
        let NodeKind::Scan { key, request } = plan.kind(id) else {
            continue;
        };
        if tried.contains(&(key, request)) || request.aggregate.is_some() {
            continue;
        }
        tried.push((key, request));
        let source = executor.catalog.get_source(key)?;
        if !matches!(source.ty.kind, Kind::List(_)) || source.ty.optional {
            continue;
        }
        if let Some(analysis) = analyze_from(plan, root, &nodes, key, request) {
            return Some(analysis);
        }
    }
    None
}

fn analyze_from(
    plan: &Plan,
    root: NodeId,
    nodes: &[NodeId],
    key: &str,
    request: &Request,
) -> Option<Analysis> {
    let mut drivers = Vec::new();
    let mut streamed = Vec::new();
    let mut fixed = Vec::new();
    let mut depends: HashSet<NodeId> = HashSet::new();
    let mut fold = None;
    for &id in nodes {
        let kind = plan.kind(id);
        // A body is run by the node it belongs to.
        if matches!(kind, NodeKind::Placeholder | NodeKind::Recurse { .. }) {
            return None;
        }
        let is_driver = matches!(
            kind,
            NodeKind::Scan { key: k, request: r } if k == key && r == request
        );
        if is_driver {
            drivers.push(id);
        } else if !slots(kind).iter().any(|slot| depends.contains(&slot.child)) {
            fixed.push(id);
            continue;
        } else if id == root && is_fold(plan, id, &depends) {
            fold = Some(id);
            continue;
        } else if !acts_per_row(plan, id, &depends) {
            return None;
        }
        depends.insert(id);
        streamed.push(id);
    }
    if !depends.contains(&root) && fold.is_none() {
        return None;
    }
    Some(Analysis {
        key: key.to_string(),
        request: request.clone(),
        drivers,
        streamed,
        fixed,
        fold,
    })
}

/// Whether the root `id` is an aggregate that can fold batches.
fn is_fold(plan: &Plan, id: NodeId, depends: &HashSet<NodeId>) -> bool {
    let NodeKind::Aggregate { signature, operand } = plan.kind(id) else {
        return false;
    };
    if !depends.contains(operand) || plan.context_depth(id) != 0 || list_depth(plan.ty(id)) != 0 {
        return false;
    }
    match signature.declared_by.name() {
        "count" | "sum" | "min" | "max" | "any" | "all" => true,
        "avg" => element_kind(plan.ty(*operand))
            .as_primitive()
            .is_some_and(|p| p.qualified_name() == "float"),
        _ => false,
    }
}

/// Whether the node `id`, which reads rows of the source, gives for each batch
/// its part of what it gives for all of them: its first list is of those rows,
/// and every list it pairs with them is of them too.
fn acts_per_row(plan: &Plan, id: NodeId, depends: &HashSet<NodeId>) -> bool {
    let all = |children: &[NodeId]| children.iter().all(|child| depends.contains(child));
    let depth = list_depth(plan.ty(id));
    if depth == 0 {
        return false;
    }
    match plan.kind(id) {
        NodeKind::FieldAccess { producer, .. } | NodeKind::Link { producer, .. } => {
            depends.contains(producer)
        }
        NodeKind::Struct { fields } => fields.iter().all(|(_, field)| depends.contains(field)),
        NodeKind::Function { arguments, .. } => all(arguments),
        NodeKind::ListLiteral { elements, depth } => *depth >= 1 && all(elements),
        NodeKind::Coalesce { value, fallback } => all(&[*value, *fallback]),
        NodeKind::HasValue { operand } => depends.contains(operand),
        NodeKind::Cast { operand, depth, .. } => *depth >= 1 && depends.contains(operand),
        NodeKind::Lift {
            producer,
            donor,
            zip_depth,
            depth,
        } => {
            let paired = depends.contains(producer) == (*zip_depth >= 1);
            *depth >= 1 && depends.contains(donor) && paired
        }
        NodeKind::Filter { input, predicate } => all(&[*input, *predicate]),
        NodeKind::Projection {
            input,
            value,
            depth,
        } => *depth >= 1 && all(&[*input, *value]),
        // Concatenating the parts gives the whole.
        NodeKind::Flatten { input } => depends.contains(input),
        NodeKind::Aggregate { operand, .. } => {
            plan.context_depth(id) >= 1 && depends.contains(operand)
        }
        // Groups of one row each of the source's lists.
        NodeKind::GroupBy { input, key } => depth >= 2 && all(&[*input, *key]),
        NodeKind::Dynamic(node) => node
            .children()
            .iter()
            .all(|(_, child)| depends.contains(child)),
        NodeKind::Apply {
            arguments, depth, ..
        } => *depth >= 1 && all(arguments),
        NodeKind::StructType { .. }
        | NodeKind::Scan { .. }
        | NodeKind::Literal { .. }
        | NodeKind::Placeholder
        | NodeKind::Recurse { .. } => false,
    }
}

/// The result of a run, a batch of rows at a time: the root's rows where it is
/// a list (none for a list that is null), and otherwise its one value. Ends
/// after an error.
pub struct RowBatches<'a> {
    executor: Executor<'a>,
    plan: &'a Plan,
    root: NodeId,
    state: State,
}

enum State {
    Start,
    Streaming(Box<Streaming>),
    Done,
}

struct Streaming {
    analysis: Analysis,
    values: Vec<Option<Value>>,
    batches: Batches,
}

impl<'a> RowBatches<'a> {
    pub fn new(executor: Executor<'a>, plan: &'a Plan, root: NodeId) -> RowBatches<'a> {
        RowBatches {
            executor,
            plan,
            root,
            state: State::Start,
        }
    }

    /// Whether the plan runs batch by batch.
    pub fn streams(&self) -> bool {
        analyze(&self.executor, self.plan, self.root).is_some()
    }

    fn start(&mut self) -> Result<Option<Streaming>, ExecutionError> {
        let Some(analysis) = analyze(&self.executor, self.plan, self.root) else {
            return Ok(None);
        };
        let source = self
            .executor
            .catalog
            .get_source(&analysis.key)
            .expect("an analyzed source");
        // A value in memory is one batch.
        let batches = match source.reader.constant() {
            Some(Value::List(rows)) => Batches::of_rows(rows.clone()),
            Some(_) => return Ok(None),
            None => source
                .reader
                .read(&[Vec::new()], &analysis.request, &self.executor.run)
                .map_err(|error| ExecutionError(error.0))?,
        };
        let no_bodies = Default::default();
        let mut values = vec![None; self.plan.len()];
        for &id in &analysis.fixed {
            self.executor
                .eval_into(self.plan, id, &mut values, &no_bodies)?;
        }
        Ok(Some(Streaming {
            analysis,
            values,
            batches,
        }))
    }

    /// Puts one batch through the streamed nodes.
    fn evaluate(&self, streaming: &mut Streaming, rows: Vec<Value>) -> Result<(), ExecutionError> {
        let batch = Value::List(rows);
        let no_bodies = Default::default();
        for &id in &streaming.analysis.streamed {
            if streaming.analysis.drivers.contains(&id) {
                streaming.values[id.index()] = Some(batch.clone());
            } else {
                self.executor
                    .eval_into(self.plan, id, &mut streaming.values, &no_bodies)?;
            }
        }
        Ok(())
    }

    /// The next batch of rows that goes through, or None at the end.
    fn step(&self, streaming: &mut Streaming) -> Result<bool, ExecutionError> {
        if self.executor.run.is_cancelled() {
            return Err(ExecutionError("cancelled".to_string()));
        }
        let Some(batch) = streaming.batches.next() else {
            return Ok(false);
        };
        let rows = batch.map_err(|error| ExecutionError(error.0))?.into_rows();
        self.evaluate(streaming, rows)?;
        Ok(true)
    }

    fn fold_batches(&self, streaming: &mut Streaming, id: NodeId) -> Result<Value, ExecutionError> {
        let NodeKind::Aggregate { signature, operand } = self.plan.kind(id) else {
            panic!("a fold of a node that is not an aggregate");
        };
        let name = signature.declared_by.name();
        let takes_errors = signature.declared_by.takes_error_elements();
        let kernel = signature.kernel.clone();
        let mut count = 0i64;
        let mut total = 0.0;
        // The result of the batches so far, where the kernel folds them.
        let mut folded: Option<Value> = None;
        let mut error: Option<Value> = None;
        let mut empty = true;
        loop {
            if !self.step(streaming)? {
                // No batch at all: the plan over no rows.
                if !empty {
                    break;
                }
                self.evaluate(streaming, Vec::new())?;
            }
            empty = false;
            let elements = match &streaming.values[operand.index()] {
                Some(Value::List(elements)) => elements,
                Some(Value::Error(message)) => return Ok(Value::Error(message.clone())),
                other => panic!("aggregate of {other:?}"),
            };
            if !takes_errors {
                if let Some(found) = elements.iter().find(|e| matches!(e, Value::Error(_))) {
                    return Ok(found.clone());
                }
            }
            match name {
                "count" => count += elements.len() as i64,
                "avg" => {
                    for element in elements {
                        let Value::Float(x) = element else {
                            panic!("avg of {element:?}");
                        };
                        total += x;
                        count += 1;
                    }
                }
                _ => {
                    let mut all = Vec::with_capacity(elements.len() + 1);
                    // An empty list's `any` and `all` is no element to fold.
                    all.extend(folded.take().filter(|v| *v != Value::Null));
                    all.extend(elements.iter().cloned());
                    let value = kernel.call(&all).unwrap_or_else(|m| Value::Error(m.into()));
                    // An error among `any`'s or `all`'s elements gives way to a
                    // later element that decides.
                    match value {
                        Value::Error(_) if takes_errors => {
                            error.get_or_insert(value);
                        }
                        Value::Error(_) => return Ok(value),
                        value => folded = Some(value),
                    }
                }
            }
        }
        Ok(match name {
            "count" => Value::Int(count),
            "avg" if count == 0 => Value::Null,
            "avg" => Value::Float(total / count as f64),
            _ => {
                let folded = folded.unwrap_or(Value::Null);
                match error {
                    Some(error) if folded != Value::Bool(name == "any") => error,
                    _ => folded,
                }
            }
        })
    }

    fn advance(&mut self) -> Result<Option<Vec<Value>>, ExecutionError> {
        let state = std::mem::replace(&mut self.state, State::Done);
        let mut streaming = match state {
            State::Done => return Ok(None),
            State::Streaming(streaming) => streaming,
            State::Start => match self.start()? {
                Some(streaming) => Box::new(streaming),
                None => {
                    let value = self.executor.execute(self.plan, self.root)?;
                    // A list root that is null has no rows.
                    let is_list = matches!(self.plan.ty(self.root).kind, Kind::List(_));
                    return Ok(match value {
                        Value::List(rows) if is_list => (!rows.is_empty()).then_some(rows),
                        Value::Null if is_list => None,
                        value => Some(vec![value]),
                    });
                }
            },
        };
        if let Some(id) = streaming.analysis.fold {
            let value = self.fold_batches(&mut streaming, id)?;
            return match first_error(&value) {
                Some(message) => Err(ExecutionError(message.to_string())),
                None => Ok(Some(vec![value])),
            };
        }
        while self.step(&mut streaming)? {
            let value = streaming.values[self.root.index()]
                .take()
                .expect("the root was evaluated");
            if let Some(message) = first_error(&value) {
                return Err(ExecutionError(message.to_string()));
            }
            let Value::List(rows) = value else {
                panic!("a streamed root is {value:?}");
            };
            if !rows.is_empty() {
                self.state = State::Streaming(streaming);
                return Ok(Some(rows));
            }
        }
        Ok(None)
    }
}

impl Iterator for RowBatches<'_> {
    type Item = Result<Vec<Value>, ExecutionError>;

    fn next(&mut self) -> Option<Self::Item> {
        self.advance().transpose()
    }
}
