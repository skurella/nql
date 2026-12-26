//! Running a plan batch by batch, where its result comes from the rows of one
//! source. The source's rows go a batch at a time through the nodes that act on
//! each row by itself, slices counting them as they pass. The batches end in the
//! result's rows, or are accumulated, keeping less than the rows, and the rest
//! of the plan then runs once on what was kept: by aggregates and an index, by a
//! `group` whose groups are only aggregated (each group keeping its aggregates),
//! and by a `sort` of which a bounded slice is taken (keeping those rows). When
//! a slice or index has all it takes, no more is read. Only one batch is held at
//! a time, besides what a link's target or another source needs. Any other plan
//! runs whole and gives one batch.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::ops::compare_keys;
use super::origin::Origin;
use super::{first_error, post_order, slots, Executor};
use crate::error::ExecutionError;
use crate::optimize::constant_limit;
use crate::package::{Batches, Limit, LinkDef, Reader, Request};
use crate::plan::lookup::LookupList;
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::plan::ops::{Operation, SortKeys};
use crate::stdlib::derived::Total;
use crate::types::element::Kind;
use crate::types::ty::{element_kind, list_depth};
use crate::types::value::{Value, ValueKey};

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
    /// A sort of the batches' rows, of which a bounded slice is kept.
    Sorted,
    /// A `group` of the batches' rows: the node itself; its key, and reads of
    /// it; and its rows per group and what is made of each.
    Group,
    Key(NodeId),
    Grouped(NodeId),
    /// One value, once all batches are through.
    End,
}

/// A `group` of the batches' rows.
struct Grouping {
    node: NodeId,
    /// The nodes evaluated per batch, on the batch's groups, in order.
    nodes: Vec<NodeId>,
    /// The aggregates of each group's rows.
    aggregates: Vec<NodeId>,
}

/// A slice or index of a sort.
struct Top {
    sort: NodeId,
    take: NodeId,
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
    groups: Vec<Grouping>,
    tops: Vec<Top>,
}

impl Analysis {
    fn grouping(&mut self, node: NodeId) -> &mut Grouping {
        self.groups
            .iter_mut()
            .find(|group| group.node == node)
            .expect("a grouping")
    }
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
        groups: Vec::new(),
        tops: Vec::new(),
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
        let grouped = children.iter().find_map(|stage| match stage {
            Stage::Grouped(group) => Some(*group),
            _ => None,
        });
        let stage = if children.contains(&Stage::Sorted) {
            top_stage(plan, id, &stages, &mut analysis)?
        } else if let Some(group) = grouped {
            grouped_stage(plan, id, group, &stages, &mut analysis)?
        } else if children.contains(&Stage::Batch) {
            // What runs once pairs nothing with the rows of a batch.
            if children.iter().any(|stage| *stage != Stage::Batch) {
                return None;
            }
            batch_stage(plan, id, &stages, &mut analysis)?
        } else {
            after_stage(plan, id, &stages)
        };
        match stage {
            Stage::Batch => analysis.batch.push(id),
            Stage::Key(group) => {
                analysis.grouping(group).nodes.push(id);
                analysis.end.push(id);
            }
            Stage::Grouped(group) => analysis.grouping(group).nodes.push(id),
            Stage::End => {
                let folded = analysis.folds.contains(&id)
                    || analysis.tops.iter().any(|top| top.take == id)
                    || analysis.groups.iter().any(|g| g.aggregates.contains(&id));
                if !folded {
                    analysis.end.push(id);
                }
            }
            Stage::Sorted | Stage::Group => {}
        }
        stages.insert(id, stage);
    }
    matches!(stages.get(&root), Some(Stage::Batch | Stage::End)).then_some(analysis)
}

/// The stage of a slice or index of a sort of the batches' rows.
fn top_stage(
    plan: &Plan,
    id: NodeId,
    stages: &HashMap<NodeId, Stage>,
    analysis: &mut Analysis,
) -> Option<Stage> {
    let NodeKind::Apply {
        arguments,
        depth: 0,
        ..
    } = plan.kind(id)
    else {
        return None;
    };
    let sort = arguments[0];
    if stages.get(&sort) != Some(&Stage::Sorted) {
        return None;
    }
    constant_limit(plan, id)?.take?;
    analysis.tops.push(Top { sort, take: id });
    Some(Stage::End)
}

/// The stage of a node made of each group's rows: an aggregate of them, which
/// folds, or more of the same rows.
fn grouped_stage(
    plan: &Plan,
    id: NodeId,
    group: NodeId,
    stages: &HashMap<NodeId, Stage>,
    analysis: &mut Analysis,
) -> Option<Stage> {
    // It may read the group's key and what is the same in every batch.
    let own = slots(plan.kind(id))
        .iter()
        .all(|slot| match stages.get(&slot.child) {
            Some(Stage::Grouped(g) | Stage::Key(g)) => *g == group,
            stage => stage.is_none(),
        });
    if !own {
        return None;
    }
    if let NodeKind::Aggregate { operand, .. } = plan.kind(id) {
        if plan.context_depth(id) == 1 && list_depth(plan.ty(id)) == 1 {
            let of_rows = matches!(stages.get(operand), Some(Stage::Grouped(_)));
            if !of_rows || !folds(plan, id) {
                return None;
            }
            analysis.grouping(group).aggregates.push(id);
            return Some(Stage::End);
        }
    }
    // Past the group and its rows, one value per row.
    let as_batch: HashMap<NodeId, Stage> = slots(plan.kind(id))
        .iter()
        .map(|slot| (slot.child, Stage::Batch))
        .collect();
    let per_row = match plan.kind(id) {
        NodeKind::Lift {
            zip_depth, depth, ..
        }
        | NodeKind::Match {
            zip_depth, depth, ..
        } => *zip_depth <= 1 && *depth >= 2,
        _ => acts_per_row(plan, id, &as_batch),
    };
    (per_row && list_depth(plan.ty(id)) >= 2).then_some(Stage::Grouped(group))
}

/// The stage of a node that reads neither a batch nor a group's rows.
fn after_stage(plan: &Plan, id: NodeId, stages: &HashMap<NodeId, Stage>) -> Stage {
    let NodeKind::FieldAccess {
        producer,
        field_name,
    } = plan.kind(id)
    else {
        return Stage::End;
    };
    match stages.get(producer) {
        Some(Stage::Group) if field_name == "key" => Stage::Key(*producer),
        Some(Stage::Group) if field_name == "value" => Stage::Grouped(*producer),
        Some(Stage::Key(group)) => Stage::Key(*group),
        _ => Stage::End,
    }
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
        NodeKind::Aggregate { operand, .. }
            if plan.context_depth(id) == 0
                && list_depth(plan.ty(id)) == 0
                && folds(plan, id)
                && batched(operand) =>
        {
            analysis.folds.push(id);
            Some(Stage::End)
        }
        NodeKind::GroupBy { input, key }
            if list_depth(plan.ty(id)) == 1 && batched(input) && batched(key) =>
        {
            analysis.groups.push(Grouping {
                node: id,
                nodes: Vec::new(),
                aggregates: Vec::new(),
            });
            Some(Stage::Group)
        }
        NodeKind::Apply {
            operation: Operation::Sort { .. },
            arguments,
            depth: 0,
        } if arguments.iter().all(batched) => Some(Stage::Sorted),
        _ => acts_per_row(plan, id, stages).then_some(Stage::Batch),
    }
}

/// Whether the aggregate `id` can take its elements a part at a time.
fn folds(plan: &Plan, id: NodeId) -> bool {
    let NodeKind::Aggregate { signature, operand } = plan.kind(id) else {
        return false;
    };
    let number = element_kind(plan.ty(*operand)).as_primitive().is_some();
    match signature.declared_by.name() {
        "count" | "min" | "max" | "any" | "all" => true,
        "sum" | "avg" => number,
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
        // Per row of the donor, matched against the whole target; where their
        // first axes are paired, the target comes with the batch too.
        NodeKind::Match {
            target,
            donor,
            zip_depth,
            depth,
            ..
        } => {
            let paired = batched(target) == (*zip_depth >= 1);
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
        // A direction changes no value.
        NodeKind::Apply {
            operation: Operation::Direct { .. },
            arguments,
            ..
        } => all(arguments),
        NodeKind::Apply {
            arguments, depth, ..
        } => *depth >= 1 && all(arguments),
        // The list is the same for every row; its keys are per row.
        NodeKind::Lookup(lookup) => {
            let list = match &lookup.list {
                LookupList::Node(node) => Some(node),
                LookupList::Scan { .. } => None,
                LookupList::Link { producer, .. } => Some(producer),
            };
            batched(&lookup.rows) && !list.is_some_and(|node| stages.contains_key(node))
        }
        NodeKind::StructType { .. }
        | NodeKind::Target { .. }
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
    groups: Vec<Groups>,
    /// Per node evaluated per batch, the rows of the batches before this one.
    before: HashMap<NodeId, usize>,
    /// Where the errors that folds, groups and tops keep came from.
    origins: Vec<(Arc<str>, Origin)>,
    tops: Vec<Kept>,
}

/// The groups of the batches so far, in order of first occurrence, each with
/// its key and what its aggregates keep.
#[derive(Default)]
struct Groups {
    places: HashMap<ValueKey, usize>,
    keys: Vec<Value>,
    folds: Vec<Vec<Fold>>,
    /// The error that the grouping is, once it is one.
    error: Option<Value>,
}

impl Groups {
    /// Takes in the groups of one batch; gives the errors it brought.
    fn add(&mut self, plan: &Plan, grouping: &Grouping, values: &[Option<Value>]) -> Vec<Arc<str>> {
        let mut found = Vec::new();
        let value = |node: NodeId| values[node.index()].as_ref().expect("evaluated");
        let groups = match value(grouping.node) {
            _ if self.error.is_some() => return found,
            Value::Error(message) => {
                self.error = Some(Value::Error(message.clone()));
                return vec![message.clone()];
            }
            Value::List(groups) => groups,
            other => panic!("groups are {other:?}"),
        };
        for (in_batch, group) in groups.iter().enumerate() {
            let Value::Struct(parts) = group else {
                panic!("a group is {group:?}");
            };
            let place = *self
                .places
                .entry(ValueKey::exact(&parts[0]))
                .or_insert_with(|| {
                    self.keys.push(parts[0].clone());
                    let folds = grouping.aggregates.iter();
                    self.folds
                        .push(folds.map(|&node| Fold::new(plan, node)).collect());
                    self.keys.len() - 1
                });
            for fold in &mut self.folds[place] {
                let operand = slots(plan.kind(fold.node))[0].child;
                found.extend(match value(operand) {
                    Value::List(rows) => fold.add(plan, &rows[in_batch]),
                    other => fold.add(plan, other),
                });
            }
        }
        found
    }

    /// Gives the group node and its aggregates their values over all batches.
    fn finish(mut self, plan: &Plan, grouping: &Grouping, values: &mut [Option<Value>]) {
        let results: Vec<Value> = (0..grouping.aggregates.len())
            .map(|i| {
                Value::List(
                    self.folds
                        .iter_mut()
                        .map(|group| group[i].finish(plan))
                        .collect(),
                )
            })
            .collect();
        for (&node, result) in grouping.aggregates.iter().zip(results) {
            let result = self.error.clone().unwrap_or(result);
            values[node.index()] = Some(result);
        }
        // Each group without its rows, which nothing after reads.
        let groups = self
            .keys
            .into_iter()
            .map(|key| Value::Struct(vec![key, Value::List(Vec::new())]))
            .collect();
        values[grouping.node.index()] = Some(self.error.unwrap_or(Value::List(groups)));
    }
}

/// The first rows of a sort, each with its key.
#[derive(Default)]
struct Kept {
    rows: Vec<(Value, Value)>,
    error: Option<Value>,
}

impl Kept {
    /// Takes in one batch; gives the errors in what is kept of it.
    fn add(&mut self, plan: &Plan, top: &Top, values: &[Option<Value>]) -> Vec<Arc<str>> {
        let NodeKind::Apply {
            operation: Operation::Sort { keys },
            arguments,
            ..
        } = plan.kind(top.sort)
        else {
            panic!("a top of what is not a sort");
        };
        let value = |i: usize| values[arguments[i].index()].as_ref().expect("evaluated");
        if self.error.is_some() {
            return Vec::new();
        }
        let (elements, by) = match (value(0), value(1)) {
            (Value::Error(message), _) | (_, Value::Error(message)) => {
                self.error = Some(Value::Error(message.clone()));
                return vec![message.clone()];
            }
            (Value::List(elements), Value::List(by)) => (elements, by),
            other => panic!("a sort of {other:?}"),
        };
        if let Some(message) = by.iter().find_map(first_error) {
            self.error = Some(Value::Error(message.clone()));
            return vec![message.clone()];
        }
        // Those kept come first among equals, as in the list.
        self.rows
            .extend(elements.iter().cloned().zip(by.iter().cloned()));
        self.sort(keys);
        let limit = constant_limit(plan, top.take).expect("a bounded slice");
        let end = limit.skip.saturating_add(limit.take.expect("a bound"));
        self.rows.truncate(end.try_into().unwrap_or(usize::MAX));
        let kept = self
            .rows
            .iter()
            .filter_map(|(element, _)| first_error(element));
        kept.cloned().collect()
    }

    fn sort(&mut self, keys: &SortKeys) {
        self.rows.sort_by(|a, b| compare_keys(&a.1, &b.1, keys));
    }

    fn finish(self, plan: &Plan, top: &Top) -> Value {
        if let Some(error) = self.error {
            return error;
        }
        let limit = constant_limit(plan, top.take).expect("a bounded slice");
        let mut rows = self
            .rows
            .into_iter()
            .map(|(element, _)| element)
            .skip(limit.skip.try_into().unwrap_or(usize::MAX));
        match plan.kind(top.take) {
            NodeKind::Apply {
                operation: Operation::Slice { .. },
                ..
            } => Value::List(rows.collect()),
            _ => rows.next().unwrap_or(Value::Null),
        }
    }
}

/// What an aggregate or index keeps of the batches.
struct Fold {
    node: NodeId,
    /// The result, once it cannot change.
    decided: Option<Value>,
    count: i64,
    total: Total,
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
            total: Total::default(),
            folded: None,
            error: None,
            skip: constant_limit(plan, node).map_or(0, |limit| limit.skip),
        }
    }

    /// Takes in the elements of one batch; gives the error it got from them,
    /// if this is the batch that brought one.
    fn add(&mut self, plan: &Plan, operand: &Value) -> Option<Arc<str>> {
        if self.decided.is_some() {
            return None;
        }
        let had = self.error.is_some();
        self.take_in(plan, operand);
        match (&self.decided, &self.error) {
            (Some(Value::Error(message)), _) => Some(message.clone()),
            (None, Some(Value::Error(message))) if !had => Some(message.clone()),
            _ => None,
        }
    }

    fn take_in(&mut self, plan: &Plan, operand: &Value) {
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
            "sum" | "avg" => self.total.add(elements),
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
        let NodeKind::Aggregate { signature, operand } = plan.kind(self.node) else {
            return Value::Null;
        };
        let element = element_kind(plan.ty(*operand)).as_primitive();
        let computed = |result: Result<Value, String>| {
            result.unwrap_or_else(|message| Value::Error(message.into()))
        };
        match signature.declared_by.name() {
            "count" => Value::Int(self.count),
            "sum" => {
                let element = element.expect("a sum of numbers");
                computed(self.total.sum(element, &signature.kernel))
            }
            "avg" => computed(self.total.mean(element.expect("a mean of numbers"))),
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

    /// Where the error that ended the batches came from.
    pub fn origin(&self) -> Option<Origin> {
        self.executor.origin()
    }

    /// Whether the batches ended because a reader failed.
    pub fn unreadable(&self) -> bool {
        self.executor.unreadable()
    }

    /// Whether the plan runs batch by batch.
    pub fn streams(&self) -> bool {
        analyze(&self.executor, self.plan, self.root).is_some()
    }

    /// The reader whose rows are read batch by batch, where the plan streams.
    pub fn driver(&self) -> Option<Arc<dyn Reader>> {
        let analysis = analyze(&self.executor, self.plan, self.root)?;
        let (reader, _) = analysis.driver.reader(&self.executor);
        Some(reader.clone())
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
        let executor = &self.executor;
        let failed = |error| executor.read_failed(error);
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
        let groups = analysis.groups.iter().map(|_| Groups::default()).collect();
        let tops = analysis.tops.iter().map(|_| Kept::default()).collect();
        Ok(Some(Streaming {
            analysis,
            values,
            batches,
            left,
            folds,
            groups,
            tops,
            before: HashMap::new(),
            origins: Vec::new(),
        }))
    }

    /// Puts one batch through the nodes that act on it.
    fn evaluate(&self, streaming: &mut Streaming, rows: Vec<Value>) -> Result<(), ExecutionError> {
        let batch = Value::List(rows);
        let no_bodies = Default::default();
        for &id in &streaming.analysis.batch {
            if let Some(Value::List(rows)) = &streaming.values[id.index()] {
                *streaming.before.entry(id).or_default() += rows.len();
            }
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
        // The errors that folds, groups and tops keep from this batch: it is
        // gone by the time one of them ends the run.
        let mut kept_errors = Vec::new();
        for fold in &mut streaming.folds {
            let operand = slots(self.plan.kind(fold.node))[0].child;
            let value = streaming.values[operand.index()]
                .as_ref()
                .expect("a fold's operand was evaluated");
            kept_errors.extend(fold.add(self.plan, value));
        }
        for (grouping, groups) in streaming.analysis.groups.iter().zip(&mut streaming.groups) {
            self.executor
                .eval_into(self.plan, grouping.node, &mut streaming.values, &no_bodies)?;
            for &id in &grouping.nodes {
                self.executor
                    .eval_into(self.plan, id, &mut streaming.values, &no_bodies)?;
            }
            kept_errors.extend(groups.add(self.plan, grouping, &streaming.values));
        }
        for (top, kept) in streaming.analysis.tops.iter().zip(&mut streaming.tops) {
            kept_errors.extend(kept.add(self.plan, top, &streaming.values));
        }
        for message in kept_errors {
            self.remember_origin(streaming, message);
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
        let analysis = &streaming.analysis;
        if analysis.batch.contains(&self.root) {
            return drained.contains(&self.root);
        }
        let done = |node: NodeId| {
            slots(self.plan.kind(node))
                .iter()
                .all(|slot| drained.contains(&slot.child))
        };
        let folded = streaming.folds.iter().all(|fold| {
            let operand = slots(self.plan.kind(fold.node))[0].child;
            fold.decided.is_some() || drained.contains(&operand)
        });
        folded
            && analysis.groups.iter().all(|group| done(group.node))
            && analysis.tops.iter().all(|top| done(top.sort))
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
        let groups = std::mem::take(&mut streaming.groups);
        for (grouping, groups) in streaming.analysis.groups.iter().zip(groups) {
            groups.finish(self.plan, grouping, &mut streaming.values);
        }
        let tops = std::mem::take(&mut streaming.tops);
        for (top, kept) in streaming.analysis.tops.iter().zip(tops) {
            streaming.values[top.take.index()] = Some(kept.finish(self.plan, top));
        }
        for &id in &streaming.analysis.end {
            self.executor
                .eval_into(self.plan, id, &mut streaming.values, &Default::default())?;
        }
        let value = streaming.values[self.root.index()]
            .take()
            .expect("the root was evaluated");
        match first_error(&value) {
            Some(message) => {
                let kept = streaming.origins.iter();
                let mut kept = kept.filter(|(known, _)| Arc::ptr_eq(known, message));
                if let Some((_, origin)) = kept.next() {
                    self.executor.set_origin(*origin);
                } else if self.executor.origin().is_none() {
                    streaming.values[self.root.index()] = Some(value.clone());
                    self.blame_in_batch(streaming, message);
                }
                Err(ExecutionError(message.to_string()))
            }
            None => Ok(value),
        }
    }

    /// Notes where an error that is kept came from, while its batch is here.
    fn remember_origin(&self, streaming: &mut Streaming, message: Arc<str>) {
        // Each takes a search of the batch, and one of them ends the run.
        const MOST: usize = 1000;
        let known = |(known, _): &(Arc<str>, Origin)| Arc::ptr_eq(known, &message);
        if streaming.origins.len() >= MOST || streaming.origins.iter().any(known) {
            return;
        }
        self.blame_in_batch(streaming, &message);
        if let Some(origin) = self.executor.take_origin() {
            streaming.origins.push((message, origin));
        }
    }

    /// Records where `message` came from among the nodes' values as they are,
    /// its row counted from the first batch.
    fn blame_in_batch(&self, streaming: &Streaming, message: &Arc<str>) {
        let analysis = &streaming.analysis;
        let mut nodes: Vec<NodeId> = [&analysis.fixed, &analysis.batch, &analysis.end]
            .into_iter()
            .flatten()
            .copied()
            .collect();
        nodes.extend(streaming.folds.iter().map(|fold| fold.node));
        nodes.sort_unstable();
        self.executor
            .blame(self.plan, nodes, &streaming.values, message);
        if let Some(origin) = self.executor.origin() {
            let before = streaming.before.get(&origin.node).copied().unwrap_or(0);
            self.executor.shift_origin(before);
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
                streaming.values[self.root.index()] = Some(value.clone());
                self.blame_in_batch(&streaming, message);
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

/// How rows that come to one source, after or among those there are, go
/// through a plan: what a view does with them without looking any row up.
pub(crate) struct Appending {
    /// The nodes that are the new rows.
    pub drivers: Vec<NodeId>,
    /// The nodes that no row changes.
    pub fixed: Vec<NodeId>,
    /// The nodes that give for the new rows their part of what they give for
    /// all, in order.
    pub rows: Vec<NodeId>,
    /// The aggregates of the whole list.
    pub folds: Vec<NodeId>,
    pub groups: Vec<AppendingGroup>,
    /// The nodes that run after, on what was folded and grouped, in order.
    pub end: Vec<NodeId>,
}

/// A group of the new rows.
pub(crate) struct AppendingGroup {
    pub node: NodeId,
    /// The nodes made of the groups, in order; reads of the key are also in
    /// `end`.
    pub nodes: Vec<NodeId>,
    /// The aggregates of each group's rows.
    pub aggregates: Vec<NodeId>,
}

/// How rows of the source `key` go through the plan, where each node takes them
/// by itself, or folds or groups them: no slice, index or sort of them.
pub(crate) fn appending(
    catalog: &crate::plan::catalog::SchemaCatalog,
    plan: &Plan,
    root: NodeId,
    key: &str,
) -> Option<Appending> {
    let executor = Executor::new(catalog);
    let mut nodes = post_order(plan, root);
    nodes.sort_unstable();
    let driver = Driver::Scan {
        key: key.to_string(),
        request: Request::default(),
    };
    let analysis = analyze_from(&executor, plan, root, &nodes, driver)?;
    let indexes = |&fold: &NodeId| matches!(plan.kind(fold), NodeKind::Apply { .. });
    let takes = !analysis.limits.is_empty() || analysis.folds.iter().any(indexes);
    if takes || !analysis.tops.is_empty() {
        return None;
    }
    let drivers = analysis.drivers;
    let mut rows = analysis.batch;
    rows.retain(|node| !drivers.contains(node));
    Some(Appending {
        fixed: analysis.fixed,
        rows,
        folds: analysis.folds,
        groups: analysis
            .groups
            .into_iter()
            .map(|group| AppendingGroup {
                node: group.node,
                nodes: group.nodes,
                aggregates: group.aggregates,
            })
            .collect(),
        end: analysis.end,
        drivers,
    })
}
