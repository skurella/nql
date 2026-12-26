//! Pushing work down to readers: the only rewrite of a built plan. Each read
//! (a `Scan` or a `Link`) whose consumers are all known offers its reader, in
//! turn, the conjuncts of a filter directly on it, an aggregate that is its
//! only consumer, and the fields used. What the reader takes `Exactly` leaves
//! the plan; `AtLeast` stays in it as well.
//!
//! A node is rewritten in place and keeps its type: the read takes the place
//! of the filter or aggregate, and what it replaces becomes unreachable.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use crate::package::{Accept, Aggregation, Reader, Request, RowExpr};
use crate::plan::catalog::SchemaCatalog;
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::plan::slots::{post_order, slots};
use crate::types::element::{Kind, PrimitiveType, StructType};
use crate::types::ty::{element_kind, element_of, list_depth, NqlType};

/// The functions a reader may be asked to filter by: none of them can fail on
/// values of their types.
const FILTER_FUNCTIONS: [&str; 11] = [
    "=",
    "!=",
    "<",
    "<=",
    ">",
    ">=",
    "and",
    "or",
    "not",
    "starts_with",
    "contains",
];

const AGGREGATES: [&str; 7] = ["count", "sum", "min", "max", "avg", "any", "all"];

/// Rewrites the plan below `root`.
pub fn push_down(plan: &mut Plan, root: NodeId, catalog: &SchemaCatalog) {
    // Filters and aggregates, inner before outer. Order and limit: offer them
    // here, between the two, when the plan has sort and slice nodes.
    for id in reachable(plan, root) {
        match plan.kind(id) {
            NodeKind::Filter { .. } => push_filter(plan, root, catalog, id),
            NodeKind::Aggregate { .. } => push_aggregate(plan, root, catalog, id),
            _ => {}
        }
    }
    push_fields(plan, root, catalog);
}

fn reachable(plan: &Plan, root: NodeId) -> Vec<NodeId> {
    let mut nodes = post_order(plan, root);
    nodes.sort_unstable();
    nodes
}

/// The nodes that read each node, among those `root` needs.
fn consumers(plan: &Plan, root: NodeId) -> HashMap<NodeId, Vec<NodeId>> {
    let mut consumers: HashMap<NodeId, Vec<NodeId>> = HashMap::new();
    for id in reachable(plan, root) {
        for slot in slots(plan.kind(id)) {
            let readers = consumers.entry(slot.child).or_default();
            if !readers.contains(&id) {
                readers.push(id);
            }
        }
    }
    consumers
}

/// A read node's reader, the fields its keys are of, what it asks so far, and
/// the type of the rows' source.
struct Read {
    reader: Arc<dyn Reader>,
    by: Vec<String>,
    request: Request,
    record: StructType,
    /// Whether it gives a list per read, of structs that are not optional.
    rows: bool,
}

impl Read {
    fn of(plan: &Plan, catalog: &SchemaCatalog, id: NodeId) -> Option<Read> {
        let (reader, by, request, ty) = match plan.kind(id) {
            NodeKind::Scan { key, request } => {
                let source = catalog.get_source(key)?;
                (
                    source.reader.clone(),
                    Vec::new(),
                    request,
                    source.ty.clone(),
                )
            }
            NodeKind::Link { link, request, .. } => (
                link.reader.clone(),
                link.to.clone(),
                request,
                link.ty.clone(),
            ),
            _ => return None,
        };
        let Kind::Struct(record) = element_kind(&ty) else {
            return None;
        };
        let rows = list_depth(&ty) == 1 && !ty.optional && !element_of(&ty).optional;
        let read = Read {
            reader,
            by,
            request: request.clone(),
            record: record.clone(),
            rows,
        };
        // A relational link whose reader does not take keys is paired from the
        // whole rows: nothing is pushed.
        if !read.by.is_empty() && read.accept(&Request::default()) != Accept::Exactly {
            return None;
        }
        Some(read)
    }

    fn accept(&self, request: &Request) -> Accept {
        let mut request = request.clone();
        request.by = self.by.clone();
        self.reader.accept(&request)
    }
}

/// The node `id` made a read like `source`, asking `request`.
fn replace_with_read(plan: &mut Plan, id: NodeId, source: NodeId, request: Request) {
    let mut kind = plan.kind(source).clone();
    set_request(&mut kind, request);
    plan.nodes[id.index()].kind = kind;
}

fn set_request(kind: &mut NodeKind, new: Request) {
    match kind {
        NodeKind::Scan { request, .. } | NodeKind::Link { request, .. } => *request = new,
        other => panic!("{other:?} is not a read"),
    }
}

// --- Filters -------------------------------------------------------------------

fn push_filter(plan: &mut Plan, root: NodeId, catalog: &SchemaCatalog, id: NodeId) {
    let NodeKind::Filter { input, predicate } = *plan.kind(id) else {
        return;
    };
    // The filter may have become unreachable since the walk began.
    if !reachable(plan, root).contains(&id) {
        return;
    }
    let Some(read) = Read::of(plan, catalog, input) else {
        return;
    };
    let depth = list_depth(plan.ty(input));
    if !read.rows || list_depth(plan.ty(predicate)) != depth {
        return;
    }
    if read.request.aggregate.is_some() || read.request.limit.is_some() {
        return;
    }
    if !only_read_by(plan, root, input, id, predicate) {
        return;
    }

    // Every conjunct must be one a reader may be given: one left behind could
    // fail on a row that the others drop.
    let mut conjuncts = Vec::new();
    split_and(plan, predicate, &mut conjuncts);
    let Some(conditions) = conjuncts
        .into_iter()
        .map(|node| row_expr(plan, node, input))
        .collect::<Option<Vec<RowExpr>>>()
    else {
        return;
    };

    let mut request = read.request.clone();
    let mut all_taken = true;
    let mut answer = Accept::No;
    for condition in conditions {
        request.filter.push(condition);
        match read.accept(&request) {
            Accept::No => {
                request.filter.pop();
                all_taken = false;
            }
            taken => answer = taken,
        }
    }
    if request.filter == read.request.filter {
        return;
    }
    if all_taken && answer == Accept::Exactly {
        replace_with_read(plan, id, input, request);
    } else {
        set_request(&mut plan.nodes[input.index()].kind, request);
    }
}

/// Whether what reads `input` is only the filter `filter` and the parts of its
/// `predicate`, and nothing else reads those parts.
fn only_read_by(
    plan: &Plan,
    root: NodeId,
    input: NodeId,
    filter: NodeId,
    predicate: NodeId,
) -> bool {
    let consumers = consumers(plan, root);
    // The nodes of the predicate that depend on the input.
    let mut parts: HashSet<NodeId> = HashSet::new();
    for node in reachable(plan, predicate) {
        let depends = slots(plan.kind(node))
            .iter()
            .any(|slot| slot.child == input || parts.contains(&slot.child));
        if depends {
            parts.insert(node);
        }
    }
    let readers = |node: NodeId| consumers.get(&node).into_iter().flatten().copied();
    if !readers(input).all(|reader| reader == filter || parts.contains(&reader)) {
        return false;
    }
    parts.iter().all(|&part| {
        part != root && readers(part).all(|reader| reader == filter || parts.contains(&reader))
    })
}

fn split_and(plan: &Plan, node: NodeId, conjuncts: &mut Vec<NodeId>) {
    match plan.kind(node) {
        NodeKind::Function {
            signature,
            arguments,
        } if signature.function.name == "and" => {
            for argument in arguments {
                split_and(plan, *argument, conjuncts);
            }
        }
        _ => conjuncts.push(node),
    }
}

fn primitive_of(ty: &NqlType) -> Option<PrimitiveType> {
    element_kind(ty).as_primitive().cloned()
}

/// `node`, one value per row of `read`, as an expression over one row; None
/// where it is not one a reader may be given.
fn row_expr(plan: &Plan, node: NodeId, read: NodeId) -> Option<RowExpr> {
    if list_depth(plan.ty(node)) != list_depth(plan.ty(read)) {
        return None;
    }
    let ty = primitive_of(plan.ty(node))?;
    match plan.kind(node) {
        NodeKind::FieldAccess {
            producer,
            field_name,
        } if *producer == read => Some(RowExpr::Field(field_name.clone(), ty)),
        NodeKind::Function {
            signature,
            arguments,
        } => {
            let name = signature.function.name.as_str();
            if !FILTER_FUNCTIONS.contains(&name) {
                return None;
            }
            let arguments = arguments
                .iter()
                .map(|&argument| row_expr(plan, argument, read))
                .collect::<Option<Vec<_>>>()?;
            Some(RowExpr::Call(Arc::from(name), arguments, ty))
        }
        NodeKind::HasValue { operand } => Some(RowExpr::Call(
            Arc::from("has_value"),
            vec![row_expr(plan, *operand, read)?],
            ty,
        )),
        // A constant: a literal, lifted to the rows, perhaps converted.
        NodeKind::Lift { .. } | NodeKind::Cast { .. } => constant(plan, node),
        _ => None,
    }
}

fn constant(plan: &Plan, node: NodeId) -> Option<RowExpr> {
    let ty = primitive_of(plan.ty(node))?;
    match plan.kind(node) {
        NodeKind::Literal { value } => Some(RowExpr::Literal(value.clone(), ty)),
        NodeKind::Lift { producer, .. } => constant(plan, *producer),
        NodeKind::Cast {
            operand,
            conversion: Some(conversion),
            cast_if: false,
            ..
        } => match constant(plan, *operand)? {
            RowExpr::Literal(value, _) => {
                let converted = (conversion.apply)(&value).ok()?;
                Some(RowExpr::Literal(converted, ty))
            }
            _ => None,
        },
        _ => None,
    }
}

// --- Aggregates -----------------------------------------------------------------

fn push_aggregate(plan: &mut Plan, root: NodeId, catalog: &SchemaCatalog, id: NodeId) {
    let NodeKind::Aggregate { signature, operand } = plan.kind(id) else {
        return;
    };
    let function = signature.declared_by.name().to_string();
    let operand = *operand;
    if !AGGREGATES.contains(&function.as_str()) || !reachable(plan, root).contains(&id) {
        return;
    }
    let Some(ty) = primitive_of(plan.ty(id)) else {
        return;
    };

    // The operand is the read itself, for `count`, or one field of it, which
    // `avg` may take through its conversion to float.
    let mut chain = vec![operand];
    let mut field_node = operand;
    if let NodeKind::Cast {
        operand: inner,
        conversion: Some(_),
        cast_if: false,
        ..
    } = plan.kind(operand)
    {
        if function == "avg" {
            field_node = *inner;
            chain.push(field_node);
        }
    }
    let (source, field) = match plan.kind(field_node) {
        NodeKind::FieldAccess {
            producer,
            field_name,
        } => {
            let Some(field_ty) = primitive_of(plan.ty(field_node)) else {
                return;
            };
            chain.push(*producer);
            (
                *producer,
                Some(RowExpr::Field(field_name.clone(), field_ty)),
            )
        }
        _ if function == "count" => (operand, None),
        _ => return,
    };

    let Some(read) = Read::of(plan, catalog, source) else {
        return;
    };
    // It folds the read's own rows, to one value for each read.
    let rows_depth = list_depth(plan.ty(source));
    let context = plan.context_depth(id);
    if !read.rows || rows_depth != context + 1 || list_depth(plan.ty(id)) != context {
        return;
    }
    if list_depth(plan.ty(operand)) != rows_depth {
        return;
    }
    if read.request.aggregate.is_some() || read.request.limit.is_some() {
        return;
    }
    // Nothing else reads the rows, or what leads from them to the aggregate.
    let consumers = consumers(plan, root);
    let mut next = id;
    for &node in &chain {
        if consumers.get(&node).map(Vec::as_slice) != Some(&[next][..]) {
            return;
        }
        next = node;
    }

    let mut request = read.request.clone();
    request.aggregate = Some(vec![Aggregation {
        name: function.clone(),
        function: Arc::from(function.as_str()),
        operand: field,
        ty,
    }]);
    if read.accept(&request) == Accept::Exactly {
        replace_with_read(plan, id, source, request);
    }
}

// --- Fields ----------------------------------------------------------------------

fn push_fields(plan: &mut Plan, root: NodeId, catalog: &SchemaCatalog) {
    let consumers = consumers(plan, root);
    // The fields each read's rows are read for; None: all of them.
    let mut used: Vec<(NodeId, Option<BTreeSet<String>>)> = Vec::new();
    for id in reachable(plan, root) {
        let request = match plan.kind(id) {
            NodeKind::Scan { request, .. } | NodeKind::Link { request, .. } => request,
            _ => continue,
        };
        if request.aggregate.is_some() {
            continue;
        }
        used.push((id, used_fields(plan, root, &consumers, id)));
    }

    // Scans of one source that differ in nothing else ask for the same fields,
    // so that it is read once.
    let shared = |plan: &Plan, id: NodeId| match plan.kind(id) {
        NodeKind::Scan { key, request } if request.is_empty() => Some(key.clone()),
        _ => None,
    };
    let mut by_source: HashMap<String, Option<BTreeSet<String>>> = HashMap::new();
    for (id, fields) in &used {
        let Some(key) = shared(plan, *id) else {
            continue;
        };
        let union = by_source
            .entry(key)
            .or_insert_with(|| Some(BTreeSet::new()));
        match (union.as_mut(), fields) {
            (Some(union), Some(fields)) => union.extend(fields.iter().cloned()),
            _ => *union = None,
        }
    }
    for (id, fields) in &mut used {
        if let Some(key) = shared(plan, *id) {
            *fields = by_source[&key].clone();
        }
    }

    for (id, fields) in used {
        let Some(fields) = fields else {
            continue;
        };
        let Some(read) = Read::of(plan, catalog, id) else {
            continue;
        };
        // In the type's order, and only where some field is left out.
        let kept: Vec<String> = read
            .record
            .fields
            .iter()
            .filter(|field| fields.contains(&field.name))
            .map(|field| field.name.clone())
            .collect();
        if kept.len() == read.record.fields.len() {
            continue;
        }
        let mut request = read.request.clone();
        request.fields = Some(kept);
        if read.accept(&request) != Accept::No {
            set_request(&mut plan.nodes[id.index()].kind, request);
        }
    }
}

/// The stored fields of `node`'s structs that its consumers read; None where
/// one may read any of them.
fn used_fields(
    plan: &Plan,
    root: NodeId,
    consumers: &HashMap<NodeId, Vec<NodeId>>,
    node: NodeId,
) -> Option<BTreeSet<String>> {
    if node == root {
        return None;
    }
    let mut fields = BTreeSet::new();
    for &consumer in consumers.get(&node).into_iter().flatten() {
        // What a node that passes the structs on is itself read for.
        let through = || used_fields(plan, root, consumers, consumer);
        match plan.kind(consumer) {
            NodeKind::FieldAccess { field_name, .. } => {
                fields.insert(field_name.clone());
            }
            NodeKind::Link { link, .. } => fields.extend(link.on.iter().cloned()),
            // The donor of a lift gives only its lengths.
            NodeKind::Lift { producer, .. } if *producer != node => {}
            NodeKind::Lift { .. }
            | NodeKind::Filter { .. }
            | NodeKind::Flatten { .. }
            | NodeKind::ListLiteral { .. }
            | NodeKind::Coalesce { .. }
            | NodeKind::Cast {
                conversion: None, ..
            } => fields.extend(through()?),
            NodeKind::Projection { value, .. } => {
                if *value == node {
                    fields.extend(through()?);
                }
            }
            NodeKind::HasValue { .. } => {}
            NodeKind::Aggregate { signature, .. } if signature.declared_by.name() == "count" => {}
            // A group's rows are read through its `value`; the key is built by
            // nodes of its own.
            NodeKind::GroupBy { input, .. } if *input == node => {
                for &read in consumers.get(&consumer).into_iter().flatten() {
                    match plan.kind(read) {
                        NodeKind::FieldAccess { field_name, .. } if field_name == "value" => {
                            fields.extend(used_fields(plan, root, consumers, read)?);
                        }
                        NodeKind::FieldAccess { .. } | NodeKind::Lift { .. } => {}
                        _ => return None,
                    }
                }
                if consumer == root {
                    return None;
                }
            }
            _ => return None,
        }
    }
    Some(fields)
}
