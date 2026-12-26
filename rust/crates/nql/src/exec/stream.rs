//! Running a plan batch by batch, where its result comes from the rows of one
//! source. The source's rows go a batch at a time through the nodes that act on
//! each row by itself, slices counting them as they pass. The batches end in the
//! result's rows, or in folds: aggregates and an index, which keep a value and
//! not the rows, and whose results the rest of the plan then runs on once. When
//! a slice or index has all it takes, no more is read. Only one batch is held at
//! a time, besides what a link's target or another source needs. Any other plan
//! runs whole and gives one batch.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::{first_error, post_order, slots, Executor};
use crate::error::ExecutionError;
use crate::optimize::constant_limit;
use crate::package::{Batches, Limit, LinkDef, Reader, Request};
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::plan::ops::Operation;
use crate::types::element::Kind;
use crate::types::ty::{element_kind, list_depth};
use crate::types::value::Value;

/// The list that is read a batch at a time: a source, or a table of a source
/// that is one struct.
#[derive(Clone)]
enum Driver {
    Scan {
        key: String,
        request: Request,
    },
    Table {
        producer: String,
        link: Arc<LinkDef>,
        request: Request,
    },
}

impl Driver {
    /// The driver the node `id` reads, if it reads a list it could be.
    fn of(executor: &Executor, plan: &Plan, id: NodeId) -> Option<Driver> {
        match plan.kind(id) {
            NodeKind::Scan { key, request } => {
                let ty = &executor.catalog.get_source(key)?.ty;
                let list = matches!(ty.kind, Kind::List(_)) && !ty.optional;
                (list && request.aggregate.is_none()).then(|| Driver::Scan {
                    key: key.clone(),
                    request: request.clone(),
                })
            }
            NodeKind::Link {
                producer,
                link,
                request,
            } => {
                let NodeKind::Scan { key, .. } = plan.kind(*producer) else {
                    return None;
                };
                let one = list_depth(plan.ty(*producer)) == 0;
                let table = matches!(link.ty.kind, Kind::List(_)) && link.on.is_empty();
                let rows = one && table && !plan.ty(*producer).optional;
                (rows && request.aggregate.is_none()).then(|| Driver::Table {
                    producer: key.clone(),
                    link: link.clone(),
                    request: request.clone(),
                })
            }
            _ => None,
        }
    }

    fn same(&self, other: &Driver) -> bool {
        match (self, other) {
            (Driver::Scan { key, request }, Driver::Scan { key: k, request: r }) => {
                key == k && request == r
            }
            (
                Driver::Table {
                    producer,
                    link,
                    request,
                },
                Driver::Table {
                    producer: p,
                    link: l,
                    request: r,
                },
            ) => producer == p && Arc::ptr_eq(link, l) && request == r,
            _ => false,
        }
    }

    fn reader<'a>(&'a self, executor: &'a Executor) -> (&'a Arc<dyn Reader>, &'a Request) {
        match self {
            Driver::Scan { key, request } => {
                let source = executor.catalog.get_source(key).expect("a driver's source");
                (&source.reader, request)
            }
            Driver::Table { link, request, .. } => (&link.reader, request),
        }
    }
}

/// What a node's value is, where it comes from the driver's rows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Stage {
    /// One part per batch.
    Batch,
    /// One value, once all batches are through.
    End,
}

/// Which nodes a batch of the driver goes through, and what runs after.
struct Analysis {
    driver: Driver,
    /// The nodes that each hold the batch.
    drivers: Vec<NodeId>,
    /// The nodes evaluated once before the batches, per batch, and once after,
    /// each in order.
    fixed: Vec<NodeId>,
    batch: Vec<NodeId>,
    end: Vec<NodeId>,
    /// The slices that count the rows passing.
    limits: HashMap<NodeId, Limit>,
    /// The aggregates and indexes that fold the batches.
    folds: Vec<NodeId>,
}

fn analyze(executor: &Executor, plan: &Plan, root: NodeId) -> Option<Analysis> {
    let mut nodes = post_order(plan, root);
    nodes.sort_unstable();
    // Each list a node reads, in turn, as the one to stream.
    let mut tried: Vec<Driver> = Vec::new();
    for &id in &nodes {
        let Some(driver) = Driver::of(executor, plan, id) else {
            continue;
        };
        if tried.iter().any(|other| other.same(&driver)) {
            continue;
        }
        tried.push(driver.clone());
        if let Some(analysis) = analyze_from(executor, plan, root, &nodes, driver) {
            return Some(analysis);
        }
    }
    None
}

fn analyze_from(
    executor: &Executor,
    plan: &Plan,
    root: NodeId,
    nodes: &[NodeId],
    driver: Driver,
) -> Option<Analysis> {
    let mut analysis = Analysis {
        driver,
        drivers: Vec::new(),
        fixed: Vec::new(),
        batch: Vec::new(),
        end: Vec::new(),
        limits: HashMap::new(),
        folds: Vec::new(),
    };
    let mut stages: HashMap<NodeId, Stage> = HashMap::new();
    for &id in nodes {
        let kind = plan.kind(id);
        // A body is run by the node it belongs to.
        if matches!(kind, NodeKind::Placeholder | NodeKind::Recurse { .. }) {
            return None;
        }
        if Driver::of(executor, plan, id).is_some_and(|d| d.same(&analysis.driver)) {
            analysis.drivers.push(id);
            analysis.batch.push(id);
            stages.insert(id, Stage::Batch);
            continue;
        }
        let children: Vec<Stage> = slots(kind)
            .iter()
            .filter_map(|slot| stages.get(&slot.child).copied())
            .collect();
        if children.is_empty() {
            analysis.fixed.push(id);
            continue;
        }
        let stage = if children.contains(&Stage::End) {
            // It runs once, so it pairs nothing with the rows of a batch.
            if children.contains(&Stage::Batch) {
                return None;
            }
            Stage::End
        } else {
            batch_stage(plan, id, &stages, &mut analysis)?
        };
        match stage {
            Stage::Batch => analysis.batch.push(id),
            Stage::End if !analysis.folds.contains(&id) => analysis.end.push(id),
            Stage::End => {}
        }
        stages.insert(id, stage);
    }
    stages.contains_key(&root).then_some(analysis)
}

/// The stage of a node whose inputs come batch by batch.
fn batch_stage(
    plan: &Plan,
    id: NodeId,
    stages: &HashMap<NodeId, Stage>,
    analysis: &mut Analysis,
) -> Option<Stage> {
    let batched = |node: &NodeId| stages.get(node) == Some(&Stage::Batch);
    match plan.kind(id) {
        NodeKind::Apply {
            operation: operation @ (Operation::Slice { .. } | Operation::Index | Operation::First),
            arguments,
            depth: 0,
        } if batched(&arguments[0]) && list_depth(plan.ty(arguments[0])) == 1 => {
            let limit = constant_limit(plan, id)?;
            if matches!(operation, Operation::Slice { .. }) {
                analysis.limits.insert(id, limit);
                Some(Stage::Batch)
            } else {
                analysis.folds.push(id);
                Some(Stage::End)
            }
        }
        NodeKind::Aggregate { operand, .. } if is_fold(plan, id) && batched(operand) => {
            analysis.folds.push(id);
            Some(Stage::End)
        }
        _ => acts_per_row(plan, id, stages).then_some(Stage::Batch),
    }
}

/// Whether the node `id` is an aggregate that can fold batches.
fn is_fold(plan: &Plan, id: NodeId) -> bool {
    let NodeKind::Aggregate { signature, operand } = plan.kind(id) else {
        return false;
    };
    if plan.context_depth(id) != 0 || list_depth(plan.ty(id)) != 0 {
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
fn acts_per_row(plan: &Plan, id: NodeId, stages: &HashMap<NodeId, Stage>) -> bool {
    let batched = |node: &NodeId| stages.get(node) == Some(&Stage::Batch);
    let all = |children: &[NodeId]| children.iter().all(batched);
    let depth = list_depth(plan.ty(id));
    if depth == 0 {
        return false;
    }
    match plan.kind(id) {
        NodeKind::FieldAccess { producer, .. } | NodeKind::Link { producer, .. } => {
            batched(producer)
        }
        NodeKind::Struct { fields } => fields.iter().all(|(_, field)| batched(field)),
        NodeKind::Function { arguments, .. } => all(arguments),
        NodeKind::ListLiteral { elements, depth } => *depth >= 1 && all(elements),
        NodeKind::Coalesce { value, fallback } => all(&[*value, *fallback]),
        NodeKind::HasValue { operand } => batched(operand),
        NodeKind::Cast { operand, depth, .. } => *depth >= 1 && batched(operand),
        NodeKind::Lift {
            producer,
            donor,
            zip_depth,
            depth,
        } => {
            let paired = batched(producer) == (*zip_depth >= 1);
            *depth >= 1 && batched(donor) && paired
        }
        NodeKind::Filter { input, predicate } => all(&[*input, *predicate]),
        NodeKind::Projection {
            input,
            value,
            depth,
        } => *depth >= 1 && all(&[*input, *value]),
        // Concatenating the parts gives the whole.
        NodeKind::Flatten { input } => batched(input),
        NodeKind::Aggregate { operand, .. } => plan.context_depth(id) >= 1 && batched(operand),
        // Groups of one row each of the source's lists.
        NodeKind::GroupBy { input, key } => depth >= 2 && all(&[*input, *key]),
        NodeKind::Dynamic(node) => node.children().iter().all(|(_, child)| batched(child)),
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
    /// Per counting slice, the rows it still skips and takes.
    left: HashMap<NodeId, (u64, Option<u64>)>,
    folds: Vec<Fold>,
}

/// What an aggregate or index keeps of the batches.
struct Fold {
    node: NodeId,
    /// The result, once it cannot change.
    decided: Option<Value>,
    count: i64,
    total: f64,
    /// The result of the batches so far, where the kernel folds them.
    folded: Option<Value>,
    error: Option<Value>,
    skip: u64,
}

impl Fold {
    fn new(plan: &Plan, node: NodeId) -> Fold {
        Fold {
            node,
            decided: None,
            count: 0,
            total: 0.0,
            folded: None,
            error: None,
            skip: constant_limit(plan, node).map_or(0, |limit| limit.skip),
        }
    }

    /// Takes in the elements of one batch.
    fn add(&mut self, plan: &Plan, operand: &Value) {
        if self.decided.is_some() {
            return;
        }
        let elements = match operand {
            Value::List(elements) => elements,
            Value::Error(message) => {
                self.decided = Some(Value::Error(message.clone()));
                return;
            }
            other => panic!("a fold of {other:?}"),
        };
        let NodeKind::Aggregate { signature, .. } = plan.kind(self.node) else {
            // An index: the element after those skipped.
            let skipped = self.skip.min(elements.len() as u64);
            self.skip -= skipped;
            self.decided = elements.get(skipped as usize).cloned();
            return;
        };
        let takes_errors = signature.declared_by.takes_error_elements();
        if !takes_errors {
            if let Some(found) = elements.iter().find(|e| matches!(e, Value::Error(_))) {
                self.decided = Some(found.clone());
                return;
            }
        }
        match signature.declared_by.name() {
            "count" => self.count += elements.len() as i64,
            "avg" => {
                for element in elements {
                    let Value::Float(x) = element else {
                        panic!("avg of {element:?}");
                    };
                    self.total += x;
                    self.count += 1;
                }
            }
            _ => {
                let mut all = Vec::with_capacity(elements.len() + 1);
                // An empty list's `any` and `all` is no element to fold.
                all.extend(self.folded.take().filter(|v| *v != Value::Null));
                all.extend(elements.iter().cloned());
                let value = signature
                    .kernel
                    .call(&all)
                    .unwrap_or_else(|m| Value::Error(m.into()));
                // An error among `any`'s or `all`'s elements gives way to a
                // later element that decides.
                match value {
                    Value::Error(_) if takes_errors => {
                        self.error.get_or_insert(value);
                    }
                    Value::Error(_) => self.decided = Some(value),
                    value => self.folded = Some(value),
                }
            }
        }
    }

    fn finish(&mut self, plan: &Plan) -> Value {
        if let Some(value) = self.decided.take() {
            return value;
        }
        let NodeKind::Aggregate { signature, .. } = plan.kind(self.node) else {
            return Value::Null;
        };
        match signature.declared_by.name() {
            "count" => Value::Int(self.count),
            "avg" if self.count == 0 => Value::Null,
            "avg" => Value::Float(self.total / self.count as f64),
            name => {
                let folded = self.folded.take().unwrap_or(Value::Null);
                match self.error.take() {
                    Some(error) if folded != Value::Bool(name == "any") => error,
                    _ => folded,
                }
            }
        }
    }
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

    /// Whether it may stop reading before the source's end: it streams, and
    /// takes a slice or an index of the rows.
    pub fn stops_early(&self) -> bool {
        analyze(&self.executor, self.plan, self.root).is_some_and(|analysis| {
            let index = |&fold: &NodeId| matches!(self.plan.kind(fold), NodeKind::Apply { .. });
            !analysis.limits.is_empty() || analysis.folds.iter().any(index)
        })
    }

    fn start(&mut self) -> Result<Option<Streaming>, ExecutionError> {
        let Some(analysis) = analyze(&self.executor, self.plan, self.root) else {
            return Ok(None);
        };
        let failed = |error: crate::package::PackageError| ExecutionError(error.0);
        let (reader, request) = analysis.driver.reader(&self.executor);
        // A value in memory is one batch.
        let batches = match reader.constant() {
            Some(Value::List(rows)) => Batches::of_rows(rows.clone()),
            Some(_) => return Ok(None),
            None => reader
                .read(&[Vec::new()], request, &self.executor.run)
                .map_err(failed)?,
        };
        let mut values = vec![None; self.plan.len()];
        for &id in &analysis.fixed {
            self.executor
                .eval_into(self.plan, id, &mut values, &Default::default())?;
        }
        let left = analysis
            .limits
            .iter()
            .map(|(&id, limit)| (id, (limit.skip, limit.take)))
            .collect();
        let folds = analysis
            .folds
            .iter()
            .map(|&id| Fold::new(self.plan, id))
            .collect();
        Ok(Some(Streaming {
            analysis,
            values,
            batches,
            left,
            folds,
        }))
    }

    /// Puts one batch through the nodes that act on it.
    fn evaluate(&self, streaming: &mut Streaming, rows: Vec<Value>) -> Result<(), ExecutionError> {
        let batch = Value::List(rows);
        let no_bodies = Default::default();
        for &id in &streaming.analysis.batch {
            if streaming.analysis.drivers.contains(&id) {
                streaming.values[id.index()] = Some(batch.clone());
            } else if let Some((skip, take)) = streaming.left.get_mut(&id) {
                let NodeKind::Apply { arguments, .. } = self.plan.kind(id) else {
                    panic!("a counting slice that is not a slice");
                };
                let value = match streaming.values[arguments[0].index()].clone() {
                    Some(Value::List(mut rows)) => {
                        let skipped = (*skip).min(rows.len() as u64);
                        *skip -= skipped;
                        rows.drain(..skipped as usize);
                        if let Some(take) = take {
                            let taken = (*take).min(rows.len() as u64);
                            *take -= taken;
                            rows.truncate(taken as usize);
                        }
                        Value::List(rows)
                    }
                    other => other.expect("a slice's input was evaluated"),
                };
                streaming.values[id.index()] = Some(value);
            } else {
                self.executor
                    .eval_into(self.plan, id, &mut streaming.values, &no_bodies)?;
            }
        }
        for fold in &mut streaming.folds {
            let operand = slots(self.plan.kind(fold.node))[0].child;
            let value = streaming.values[operand.index()]
                .as_ref()
                .expect("a fold's operand was evaluated");
            fold.add(self.plan, value);
        }
        Ok(())
    }

    /// Whether no further batch can change the result: what would take it in
    /// has all it takes.
    fn satisfied(&self, streaming: &Streaming) -> bool {
        // The nodes that are empty from now on.
        let mut drained: HashSet<NodeId> = HashSet::new();
        for &id in &streaming.analysis.batch {
            if streaming.analysis.drivers.contains(&id) {
                continue;
            }
            let full = matches!(streaming.left.get(&id), Some((_, Some(0))));
            let fed = slots(self.plan.kind(id))
                .iter()
                .filter(|slot| streaming.analysis.batch.contains(&slot.child))
                .all(|slot| drained.contains(&slot.child));
            if full || fed {
                drained.insert(id);
            }
        }
        if streaming.folds.is_empty() {
            return drained.contains(&self.root);
        }
        streaming.folds.iter().all(|fold| {
            let operand = slots(self.plan.kind(fold.node))[0].child;
            fold.decided.is_some() || drained.contains(&operand)
        })
    }

    /// Puts the next batch through, or says that there is none to read.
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

    /// All the batches, then the nodes that run once after them.
    fn finish(&self, streaming: &mut Streaming) -> Result<Value, ExecutionError> {
        let mut any = false;
        while self.step(streaming)? {
            any = true;
            if self.satisfied(streaming) {
                break;
            }
        }
        // No batch at all: the plan over no rows.
        if !any {
            self.evaluate(streaming, Vec::new())?;
        }
        for fold in &mut streaming.folds {
            streaming.values[fold.node.index()] = Some(fold.finish(self.plan));
        }
        for &id in &streaming.analysis.end {
            self.executor
                .eval_into(self.plan, id, &mut streaming.values, &Default::default())?;
        }
        let value = streaming.values[self.root.index()]
            .take()
            .expect("the root was evaluated");
        match first_error(&value) {
            Some(message) => Err(ExecutionError(message.to_string())),
            None => Ok(value),
        }
    }

    /// The result of a run that does not stream, as batches give it.
    fn rows_of(&self, value: Value) -> Option<Vec<Value>> {
        let is_list = matches!(self.plan.ty(self.root).kind, Kind::List(_));
        match value {
            Value::List(rows) if is_list => (!rows.is_empty()).then_some(rows),
            // A list root that is null has no rows.
            Value::Null if is_list => None,
            value => Some(vec![value]),
        }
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
                    return Ok(self.rows_of(value));
                }
            },
        };
        if !streaming.analysis.batch.contains(&self.root) {
            let value = self.finish(&mut streaming)?;
            return Ok(self.rows_of(value));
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
            let satisfied = self.satisfied(&streaming);
            if !rows.is_empty() {
                if !satisfied {
                    self.state = State::Streaming(streaming);
                }
                return Ok(Some(rows));
            }
            if satisfied {
                break;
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
