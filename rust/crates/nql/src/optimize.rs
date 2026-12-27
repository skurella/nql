//! Rewrites of a built plan: computing once what does not depend on the row
//! (`lifting`), running filters by equality as matches (`matching`), and pushing work down to readers. Each read
//! (a `Scan` or a `Link`) whose consumers are all known offers its reader, in
//! turn, the conjuncts of a filter directly on it, the order of a sort by
//! fields, a slice or index with constant bounds, an aggregate, and the fields
//! used. A filter of one list by equal fields, per row of a context, becomes a
//! `Lookup` by key. What the reader takes `Exactly` leaves the plan. A filter it answers
//! `AtLeast` stays in the plan as well, so that nothing after it is offered;
//! for anything else only `Exactly` counts.
//!
//! A node is rewritten in place and keeps its type: the read takes the place
//! of the filter or aggregate, and what it replaces becomes unreachable.

mod lifting;
mod matching;

pub use lifting::{lifted_out, tables_once};
pub use matching::{links_as_matches, matches, Rewritten};

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use crate::package::{Accept, Aggregation, Direction, Limit, LinkDef, Reader, Request, RowExpr};
use crate::plan::catalog::SchemaCatalog;
use crate::plan::keys;
use crate::plan::lookup::{Converting, Lookup, LookupKey, LookupList};
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::plan::ops::{Operation, SortKeys};
use crate::plan::slots::{post_order, slots};
use crate::types::domain::Domain;
use crate::types::element::{Kind, PrimitiveType, StructType};
use crate::types::ty::{element_kind, element_of, list_depth, struct_element, NqlType};
use crate::types::value::Value;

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
    // Inner before outer.
    for id in reachable(plan, root) {
        match plan.kind(id) {
            NodeKind::Filter { .. } => {
                if !look_up(plan, catalog, id) {
                    push_filter(plan, root, catalog, id);
                }
            }
            NodeKind::Apply {
                operation: Operation::Sort { .. },
                ..
            } => push_order(plan, root, catalog, id),
            NodeKind::Apply {
                operation: Operation::Slice { .. } | Operation::Index,
                ..
            } => push_limit(plan, root, catalog, id),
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
    /// The record of its rows; None where they are not structs.
    record: Option<StructType>,
    /// Whether it gives a list per read, which can be sliced.
    listed: bool,
    /// Whether that list is of structs that are not optional, which can be
    /// filtered, ordered and aggregated.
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
            NodeKind::Link {
                producer,
                link,
                request,
            } => {
                if !keyed_link(struct_element(plan.ty(*producer)), link) {
                    return None;
                }
                (
                    link.reader.clone(),
                    link.to.clone(),
                    request,
                    link.ty.clone(),
                )
            }
            _ => return None,
        };
        let record = match element_kind(&ty) {
            Kind::Struct(record) => Some(record.clone()),
            _ => None,
        };
        let listed = list_depth(&ty) == 1 && !ty.optional;
        let rows = listed && record.is_some() && !element_of(&ty).optional;
        let read = Read {
            reader,
            by,
            request: request.clone(),
            record,
            listed,
            rows,
        };
        // A relational link whose reader does not take keys is paired from the
        // whole rows: nothing is pushed.
        if !read.by.is_empty() && read.accept(&Request::default()) != Accept::Exactly {
            return None;
        }
        Some(read)
    }

    /// A keyed lookup, to which only the fields used are still pushed.
    fn of_lookup(plan: &Plan, catalog: &SchemaCatalog, id: NodeId) -> Option<Read> {
        let NodeKind::Lookup(lookup) = plan.kind(id) else {
            return None;
        };
        let reader = match &lookup.list {
            LookupList::Scan { key } => catalog.get_source(key)?.reader.clone(),
            LookupList::Link { link, .. } => link.reader.clone(),
            LookupList::Node(_) => return None,
        };
        let Kind::Struct(record) = element_kind(plan.ty(id)) else {
            return None;
        };
        Some(Read {
            reader,
            by: lookup.keys.iter().map(|k| k.field.clone()).collect(),
            request: lookup.request.clone(),
            record: Some(record.clone()),
            listed: true,
            rows: true,
        })
    }

    fn accept(&self, request: &Request) -> Accept {
        let mut request = request.clone();
        request.by = self.by.clone();
        self.reader.accept(&request)
    }
}

/// Whether the reader of a relational link can be asked for its keys, from
/// structs of `record`; where it cannot, the pairs are found in memory.
fn keyed_link(record: &StructType, link: &LinkDef) -> bool {
    // A link with no `to` fields is its reader's to answer, whatever it gives.
    if link.to.is_empty() {
        return true;
    }
    let target = struct_element(&link.ty);
    let primitive =
        |record: &StructType, name: &String| record.field(name)?.ty.kind.as_primitive().cloned();
    link.on.iter().zip(&link.to).all(|(on, to)| {
        match (primitive(record, on), primitive(target, to)) {
            (Some(on), Some(to)) => keys::keyed(&on, &to),
            _ => true,
        }
    })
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
        NodeKind::Lookup(lookup) => lookup.request = new,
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
    let split = conjuncts.len() > 1;
    let Some(conditions) = conjuncts
        .into_iter()
        .map(|node| row_expr(plan, node, input))
        .collect::<Option<Vec<RowExpr>>>()
    else {
        return;
    };

    let (mut request, mut all_taken, mut answer) = offer(&read, conditions);
    // Of a null and a failing condition `and` is the error, and two conditions
    // would drop the row instead: unless the reader has no error to give
    // (`Exactly`, all of them), it is offered such an `and` whole.
    let exact = all_taken && answer == Accept::Exactly;
    if split && !exact && splits_optional(plan, predicate) {
        let Some(whole) = row_expr(plan, predicate, input) else {
            return;
        };
        (request, all_taken, answer) = offer(&read, vec![whole]);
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

/// `read`'s request with those of `conditions` added that its reader takes,
/// whether that is all of them, and its answer to the last it took.
fn offer(read: &Read, conditions: Vec<RowExpr>) -> (Request, bool, Accept) {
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
    (request, all_taken, answer)
}

/// Whether `split_and` takes apart an `and` of an operand that may be null.
fn splits_optional(plan: &Plan, node: NodeId) -> bool {
    match plan.kind(node) {
        NodeKind::Function {
            signature,
            arguments,
        } if signature.function.name == "and" => arguments
            .iter()
            .any(|&a| element_of(plan.ty(a)).optional || splits_optional(plan, a)),
        _ => false,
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
        // `e ?? literal`, which is how a filter reads a nullable column.
        NodeKind::Coalesce { value, fallback } => {
            let fallback = constant(plan, *fallback)?;
            let value = row_expr(plan, *value, read)?;
            Some(RowExpr::Call(Arc::from("??"), vec![value, fallback], ty))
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
                let converted = conversion.apply(&value).ok()?;
                Some(RowExpr::Literal(converted, ty))
            }
            _ => None,
        },
        _ => None,
    }
}

// --- Lookups ---------------------------------------------------------------------

/// Where `node` is one list broadcast to the rows of the first `context` axes:
/// the list, and the node giving those rows.
fn broadcast_list(plan: &Plan, node: NodeId, context: usize) -> Option<(LookupList, NodeId)> {
    // A lift of a whole value to each row.
    let lifted = |node: NodeId| match *plan.kind(node) {
        NodeKind::Lift {
            producer,
            donor,
            zip_depth: 0,
            depth,
        } if depth == context => Some((producer, donor)),
        _ => None,
    };
    if let Some((list, rows)) = lifted(node) {
        return (list_depth(plan.ty(list)) == 1).then_some((LookupList::Node(list), rows));
    }
    // A table of the one struct that each row has.
    let NodeKind::Link {
        producer,
        link,
        request,
    } = plan.kind(node)
    else {
        return None;
    };
    let (producer, rows) = lifted(*producer)?;
    let table = link.on.is_empty() && matches!(link.ty.kind, Kind::List(_));
    let whole = table && request.is_empty() && list_depth(plan.ty(producer)) == 0;
    whole.then(|| {
        let list = LookupList::Link {
            producer,
            link: link.clone(),
        };
        (list, rows)
    })
}

/// `node` without the conversions it applies to each value, those innermost
/// first.
fn unconverted(plan: &Plan, mut node: NodeId) -> (NodeId, Vec<Converting>) {
    let mut conversions = Vec::new();
    while let NodeKind::Cast {
        operand,
        conversion: Some(conversion),
        cast_if: false,
        ..
    } = plan.kind(node)
    {
        conversions.push(Converting {
            conversion: conversion.clone(),
            target: element_of(plan.ty(node)).clone(),
        });
        node = *operand;
    }
    conversions.reverse();
    (node, conversions)
}

/// The field of an element of `list` that `node` is, with what converts it.
/// Where the list is lifted to the rows, the casts may be of the list's own
/// field, below a lift as the list's (`lifted_out`).
fn element_field(
    plan: &Plan,
    node: NodeId,
    list: NodeId,
    context: usize,
) -> Option<(String, Vec<Converting>)> {
    let (inner, mut conversions) = unconverted(plan, node);
    match *plan.kind(inner) {
        NodeKind::FieldAccess {
            producer,
            ref field_name,
        } if producer == list => Some((field_name.clone(), conversions)),
        NodeKind::Lift {
            producer,
            donor,
            zip_depth: 0,
            depth,
        } if depth == context => {
            let NodeKind::Lift {
                producer: whole,
                donor: rows,
                zip_depth: 0,
                depth: lifted,
            } = *plan.kind(list)
            else {
                return None;
            };
            if donor != rows || lifted != depth {
                return None;
            }
            let (name, mut first) = element_field(plan, producer, whole, context)?;
            first.append(&mut conversions);
            Some((name, first))
        }
        _ => None,
    }
}

/// The condition `field of an element of `list` = a value per row`, if that is
/// what `node` is, perhaps with `?? false` for nulls, which match nothing.
fn lookup_key(plan: &Plan, mut node: NodeId, list: NodeId, context: usize) -> Option<LookupKey> {
    let mut null_false = false;
    if let NodeKind::Coalesce { value, fallback } = *plan.kind(node) {
        match constant(plan, fallback)? {
            RowExpr::Literal(Value::Bool(false), _) => (node, null_false) = (value, true),
            _ => return None,
        }
    }
    let NodeKind::Function {
        signature,
        arguments,
    } = plan.kind(node)
    else {
        return None;
    };
    let &[left, right] = arguments.as_slice() else {
        return None;
    };
    if signature.function.name != "=" {
        return None;
    }
    let field = |side: NodeId| element_field(plan, side, list, context);
    let value = |side: NodeId| {
        let ty = primitive_of(plan.ty(side))?;
        let (mut inner, conversions) = unconverted(plan, side);
        // Fields read from what is lifted, such as `c.id`.
        let mut path = Vec::new();
        while let NodeKind::FieldAccess {
            producer,
            field_name,
        } = plan.kind(inner)
        {
            let at = struct_element(plan.ty(*producer)).field_index(field_name)?;
            path.push((field_name.clone(), at));
            inner = *producer;
        }
        path.reverse();
        match *plan.kind(inner) {
            NodeKind::Lift {
                producer,
                zip_depth,
                depth,
                ..
            } if depth == context + 1
                && zip_depth <= context
                && list_depth(plan.ty(producer)) == zip_depth =>
            {
                Some((producer, zip_depth, conversions, path, ty))
            }
            _ => None,
        }
    };
    let (field_first, (name, field_conversions), (node, depth, value_conversions, path, ty)) =
        match (field(left), value(right)) {
            (Some(field), Some(value)) => (true, field, value),
            _ => (false, field(right)?, value(left)?),
        };
    // Values that match by their form: not a float against an exact number.
    let float = |side: NodeId| {
        element_kind(plan.ty(side))
            .as_primitive()
            .is_some_and(|p| matches!(p.domain(), Domain::Float { .. }))
    };
    (float(left) == float(right)).then_some(LookupKey {
        field: name,
        field_conversions,
        value: node,
        depth,
        path,
        value_conversions,
        ty,
        field_first,
        null_false,
    })
}

/// Whether the reader of a list gives the rows of keys of `fields`, and can
/// say no value of them is an error.
fn reads_by(reader: &Arc<dyn Reader>, record: &StructType, keys: &[LookupKey]) -> bool {
    let by = Request {
        by: keys.iter().map(|k| k.field.clone()).collect(),
        ..Request::default()
    };
    // A filter of the fields, which a reader takes exactly only where their
    // values are all of their types.
    let conditions = keys.iter().map(|key| {
        let field = record.get_field(&key.field);
        let ty = primitive_of(&field.ty)?;
        let operand = RowExpr::Field(key.field.clone(), ty);
        let both = vec![operand.clone(), operand];
        Some(RowExpr::Call(Arc::from("="), both, PrimitiveType::bool()))
    });
    let Some(filter) = conditions.collect::<Option<Vec<_>>>() else {
        return false;
    };
    let whole = Request {
        filter,
        ..Request::default()
    };
    reader.accept(&by) == Accept::Exactly && reader.accept(&whole) == Accept::Exactly
}

/// Makes the filter `id` a lookup by key, where it is one: `list[f = x and …]`
/// inside a context, the list the same in every row.
fn look_up(plan: &mut Plan, catalog: &SchemaCatalog, id: NodeId) -> bool {
    let NodeKind::Filter { input, predicate } = *plan.kind(id) else {
        return false;
    };
    let Some(context) = list_depth(plan.ty(input)).checked_sub(1) else {
        return false;
    };
    if context == 0 || list_depth(plan.ty(predicate)) != context + 1 {
        return false;
    }
    let Some((mut list, rows)) = broadcast_list(plan, input, context) else {
        return false;
    };
    let mut conjuncts = Vec::new();
    split_and(plan, predicate, &mut conjuncts);
    let Some(keys) = conjuncts
        .into_iter()
        .map(|node| lookup_key(plan, node, input, context))
        .collect::<Option<Vec<LookupKey>>>()
    else {
        return false;
    };
    // Constants alone are a filter like any other.
    if keys.iter().all(|key| key.depth == 0) {
        return false;
    }
    let Kind::Struct(record) = element_kind(plan.ty(input)).clone() else {
        return false;
    };

    // A keyed read where the keys are of the fields' own types, as read.
    let as_read = keys.iter().enumerate().all(|(i, key)| {
        let unconverted = key.field_conversions.is_empty() && key.value_conversions.is_empty();
        let field = primitive_of(&record.get_field(&key.field).ty);
        let exact = field
            .as_ref()
            .is_some_and(|p| !matches!(p.domain(), Domain::Float { .. }));
        let same = field.as_ref() == Some(&key.ty);
        let once = keys[..i].iter().all(|other| other.field != key.field);
        unconverted && exact && same && once
    });
    // The list as a read that could be asked for keys.
    let read = match &list {
        LookupList::Node(node) => match plan.kind(*node) {
            NodeKind::Scan { key, request } if request.is_empty() => {
                Some(LookupList::Scan { key: key.clone() })
            }
            NodeKind::Link {
                producer,
                link,
                request,
            } if request.is_empty()
                && link.on.is_empty()
                && list_depth(plan.ty(*producer)) == 0 =>
            {
                Some(LookupList::Link {
                    producer: *producer,
                    link: link.clone(),
                })
            }
            _ => None,
        },
        other => Some(other.clone()),
    };
    let reader = match &read {
        Some(LookupList::Scan { key }) => catalog.get_source(key).map(|s| &s.reader),
        Some(LookupList::Link { link, .. }) => Some(&link.reader),
        _ => None,
    };
    let by_key = as_read
        && reader
            .is_some_and(|reader| reader.constant().is_none() && reads_by(reader, &record, &keys));
    if by_key {
        list = read.expect("a read with a reader");
    }
    plan.nodes[id.index()].kind = NodeKind::Lookup(Box::new(Lookup {
        list,
        rows,
        context,
        keys,
        by_key,
        request: Request::default(),
    }));
    true
}

// --- Order ----------------------------------------------------------------------

/// A sort by fields of a read's rows, as the read's order.
fn push_order(plan: &mut Plan, root: NodeId, catalog: &SchemaCatalog, id: NodeId) {
    let NodeKind::Apply {
        operation: Operation::Sort { keys },
        arguments,
        depth,
    } = plan.kind(id)
    else {
        return;
    };
    let (&[input, by], depth) = (arguments.as_slice(), *depth) else {
        panic!("a sort of {} arguments", arguments.len());
    };
    // `by:` is a struct of keys, or one value per row that is the key.
    let keys: Vec<(NodeId, bool)> = match keys {
        SortKeys::Fields(keys) => {
            let NodeKind::Struct { fields } = plan.kind(by) else {
                return;
            };
            let fields = fields.iter().zip(keys);
            fields
                .map(|((_, node), key)| (*node, key.descending))
                .collect()
        }
        SortKeys::Element(key) if by != input => vec![(by, key.descending)],
        SortKeys::Element(_) => return,
    };
    if !reachable(plan, root).contains(&id) {
        return;
    }
    let Some(read) = Read::of(plan, catalog, input) else {
        return;
    };
    let sorts_the_rows = read.rows && list_depth(plan.ty(input)) == depth + 1;
    let ordered = !read.request.order.is_empty();
    let limited = read.request.limit.is_some() || read.request.aggregate.is_some();
    if !sorts_the_rows || ordered || limited {
        return;
    }
    // Each key is a field of the rows, perhaps marked with its direction.
    let order = keys
        .into_iter()
        .map(|(mut node, descending)| {
            while let NodeKind::Apply {
                operation: Operation::Direct { .. },
                arguments,
                ..
            } = plan.kind(node)
            {
                node = arguments[0];
            }
            let expression = row_expr(plan, node, input)?;
            matches!(expression, RowExpr::Field(..)).then_some(())?;
            let direction = match descending {
                true => Direction::Descending,
                false => Direction::Ascending,
            };
            Some((expression, direction))
        })
        .collect::<Option<Vec<_>>>();
    let Some(order) = order else {
        return;
    };
    if !only_read_by(plan, root, input, id, by) {
        return;
    }
    let mut request = read.request.clone();
    request.order = order;
    if read.accept(&request) == Accept::Exactly {
        replace_with_read(plan, id, input, request);
    }
}

// --- Limits ---------------------------------------------------------------------

/// The rows a slice or index with constant, non-negative bounds takes of its
/// list, or None.
pub(crate) fn constant_limit(plan: &Plan, id: NodeId) -> Option<Limit> {
    let NodeKind::Apply {
        operation,
        arguments,
        ..
    } = plan.kind(id)
    else {
        return None;
    };
    let mut bounds = arguments[1..]
        .iter()
        .map(|&bound| match constant(plan, bound) {
            Some(RowExpr::Literal(Value::Int(n), _)) => u64::try_from(n).ok(),
            _ => None,
        });
    match operation {
        Operation::Index => Some(Limit {
            skip: bounds.next()??,
            take: Some(1),
        }),
        Operation::First => Some(Limit {
            skip: 0,
            take: Some(1),
        }),
        Operation::Slice { from, to } => {
            let skip = if *from { bounds.next()?? } else { 0 };
            let take = match to {
                true => Some(bounds.next()??.saturating_sub(skip)),
                false => None,
            };
            Some(Limit { skip, take })
        }
        _ => None,
    }
}

fn push_limit(plan: &mut Plan, root: NodeId, catalog: &SchemaCatalog, id: NodeId) {
    let NodeKind::Apply {
        operation,
        arguments,
        depth,
    } = plan.kind(id)
    else {
        return;
    };
    let is_index = matches!(operation, Operation::Index);
    let (input, depth) = (arguments[0], *depth);
    if !reachable(plan, root).contains(&id) {
        return;
    }
    let Some(read) = Read::of(plan, catalog, input) else {
        return;
    };
    if !read.listed || list_depth(plan.ty(input)) != depth + 1 {
        return;
    }
    if read.request.limit.is_some() || read.request.aggregate.is_some() {
        return;
    }

    // Everything that reads the rows takes some of them.
    let consumers = consumers(plan, root);
    let readers = consumers.get(&input).cloned().unwrap_or_default();
    if input == root {
        return;
    }
    let limits = readers
        .iter()
        .map(|&reader| match plan.kind(reader) {
            NodeKind::Apply { arguments, .. } if arguments[0] == input => {
                constant_limit(plan, reader)
            }
            _ => None,
        })
        .collect::<Option<Vec<Limit>>>();
    let Some(limits) = limits else {
        return;
    };

    let mut request = read.request.clone();
    if let [limit] = limits[..] {
        // The read gives exactly the slice.
        request.limit = Some(limit);
        if read.accept(&request) != Accept::Exactly {
            return;
        }
        if is_index {
            set_request(&mut plan.nodes[input.index()].kind, request);
            plan.nodes[id.index()].kind = NodeKind::Apply {
                operation: Operation::First,
                arguments: vec![input],
                depth,
            };
        } else {
            replace_with_read(plan, id, input, request);
        }
        return;
    }
    // Several take of them: the read gives the rows up to the last taken, and
    // each takes its own as before.
    let ends = limits
        .iter()
        .map(|limit| Some(limit.skip.saturating_add(limit.take?)))
        .collect::<Option<Vec<u64>>>();
    let Some(end) = ends.and_then(|ends| ends.into_iter().max()) else {
        return;
    };
    request.limit = Some(Limit {
        skip: 0,
        take: Some(end),
    });
    if read.accept(&request) == Accept::Exactly {
        set_request(&mut plan.nodes[input.index()].kind, request);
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
    if read.request.aggregate.is_some() {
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
    let NodeKind::Aggregate { signature, .. } = plan.kind(id) else {
        unreachable!("matched above");
    };
    let Ok(empty) = signature.kernel.call(&[]) else {
        return;
    };
    request.aggregate = Some(vec![Aggregation {
        name: function.clone(),
        function: Arc::from(function.as_str()),
        operand: field,
        ty,
        empty,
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
            NodeKind::Lookup(lookup) if lookup.by_key => &lookup.request,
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
        let Some(read) = Read::of(plan, catalog, id).or_else(|| Read::of_lookup(plan, catalog, id))
        else {
            continue;
        };
        // In the type's order, and only where some field is left out.
        let Some(record) = &read.record else {
            continue;
        };
        let kept: Vec<String> = record
            .fields
            .iter()
            .filter(|field| fields.contains(&field.name))
            .map(|field| field.name.clone())
            .collect();
        if kept.len() == record.fields.len() {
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
            // The list's structs are passed on, and compared by the key fields;
            // a key may read a field; the rows looked up for give only their
            // lengths.
            NodeKind::Lookup(lookup) => {
                for key in lookup.keys.iter().filter(|key| key.value == node) {
                    fields.insert(key.path.first()?.0.clone());
                }
                if matches!(lookup.list, LookupList::Node(list) if list == node) {
                    fields.extend(lookup.keys.iter().map(|k| k.field.clone()));
                    fields.extend(through()?);
                }
            }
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
            // These give some of the rows, or the rows in another order.
            NodeKind::Apply {
                operation:
                    Operation::Slice { .. }
                    | Operation::Index
                    | Operation::First
                    | Operation::Sort { .. },
                arguments,
                ..
            // A sort by the rows themselves compares every field.
            } if arguments[0] == node && arguments.get(1) != Some(&node) => {
                fields.extend(through()?)
            }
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
