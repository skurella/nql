//! The executor: a port of `python/nql/exec/executor.py`.
//!
//! It evaluates the nodes reachable from the root, in id order (children
//! before parents), into a vector of values; a node's value is computed from
//! its children's. An error value is an ordinary value that nodes pass
//! along; the query raises one only if its result holds it.
//!
//! The builder runs it too, on a cast's target, so it is part of the planner.

mod chunked;
mod dynamic;
mod json;
mod lookup;
mod matching;
mod ops;
pub mod origin;
pub(crate) mod read;
pub(crate) mod recurse;
pub mod stream;

#[cfg(test)]
mod tests;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::Arc;

use crate::error::ExecutionError;
use crate::package::PackageError;
use crate::package::Run;
use crate::plan::catalog::{Conversion, SchemaCatalog};
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::plan::slots::{post_order, slots};
use crate::types::element::Kind;
use crate::types::syntax::type_syntax;
use crate::types::ty::{
    cardinality_of, element_kind, list_depth, same_kind, strip, struct_element, NqlType,
};
use crate::types::value::{Value, ValueKey};

pub use json::format_result_json;

/// What running a plan gives, as the snapshots describe it: `("result", json)`
/// or `("execution error", message)`.
pub fn describe_result(
    plan: &Plan,
    root: NodeId,
    catalog: &SchemaCatalog,
) -> (&'static str, String) {
    describe_with(Executor::new(catalog), plan, root)
}

/// As `describe_result`, asserting that each node's value conforms to its type.
#[cfg(feature = "std")]
pub fn describe_result_checked(
    plan: &Plan,
    root: NodeId,
    catalog: &SchemaCatalog,
) -> (&'static str, String) {
    describe_with(Executor::new(catalog).checked(), plan, root)
}

fn describe_with(executor: Executor, plan: &Plan, root: NodeId) -> (&'static str, String) {
    match executor.execute(plan, root) {
        Ok(value) => ("result", format_result_json(&value, plan.ty(root))),
        Err(error) => ("execution error", error.0),
    }
}

/// Runs plans against a schema catalog.
pub struct Executor<'a> {
    catalog: &'a SchemaCatalog,
    checked: bool,
    known: HashMap<NodeId, Value>,
    /// What a reader's rows are now, by its address, in place of reading it.
    overrides: HashMap<usize, Value>,
    run: Run,
    /// What this run has read whole, so that each source is read once.
    reads: RefCell<read::ReadCache>,
    /// Where the error that ended the run came from, once one has.
    origin: Cell<Option<origin::Origin>>,
    /// Whether a reader failed, which is its package's error, not the query's.
    unreadable: Cell<bool>,
}

impl<'a> Executor<'a> {
    pub fn new(catalog: &'a SchemaCatalog) -> Executor<'a> {
        Executor {
            catalog,
            checked: false,
            known: HashMap::new(),
            overrides: HashMap::new(),
            run: Run::new(),
            reads: RefCell::default(),
            origin: Cell::new(None),
            unreadable: Cell::new(false),
        }
    }

    /// Reads as part of `run`, which may be cancelled.
    pub fn in_run(mut self, run: Run) -> Executor<'a> {
        self.run = run;
        self
    }

    /// An executor that asserts, after each node, that its value conforms to
    /// its type (`tests/type_checked_executor.py`).
    #[cfg(feature = "std")]
    pub fn checked(mut self) -> Executor<'a> {
        self.checked = true;
        self
    }

    /// Gives values for some nodes up front, so they are not executed, nor
    /// what only they read.
    pub fn with_known(mut self, known: HashMap<NodeId, Value>) -> Executor<'a> {
        self.known = known;
        self
    }

    /// Gives `value` as what the reader at `address` holds.
    pub(crate) fn with_source(mut self, address: usize, value: Value) -> Executor<'a> {
        self.overrides.insert(address, value);
        self
    }

    /// The value of `root`; if it holds error values, the first of them
    /// (walking struct fields in type order and list elements in order) is
    /// the `ExecutionError`. Error values the value does not hold are never
    /// raised.
    pub fn execute(&self, plan: &Plan, root: NodeId) -> Result<Value, ExecutionError> {
        let mut values = self.values(plan, root)?;
        if let Some(message) = values[root.index()].as_ref().and_then(first_error) {
            let mut evaluated = post_order(plan, root);
            evaluated.sort_unstable();
            evaluated.retain(|id| values[id.index()].is_some());
            self.blame(plan, evaluated, &values, message);
            return Err(ExecutionError(message.to_string()));
        }
        Ok(values[root.index()].take().expect("the root was evaluated"))
    }

    /// The value of each node evaluated for `root`, errors and all.
    pub(crate) fn values(
        &self,
        plan: &Plan,
        root: NodeId,
    ) -> Result<Vec<Option<Value>>, ExecutionError> {
        let mut values: Vec<Option<Value>> = vec![None; plan.len()];
        let reachable = match self.known.is_empty() {
            true => {
                let mut reachable = post_order(plan, root);
                reachable.sort_unstable();
                reachable
            }
            false => {
                for (node, value) in &self.known {
                    values[node.index()] = Some(value.clone());
                }
                self.reachable_past_known(plan, root)
            }
        };
        // A node that depends on a placeholder is evaluated by the node that
        // runs its body.
        let bound = recurse::placeholders(plan, &reachable);
        for &id in &reachable {
            if bound.get(&id).is_some_and(|needed| !needed.is_empty()) {
                continue;
            }
            self.eval_into(plan, id, &mut values, &bound)?;
        }
        Ok(values)
    }

    /// Where the error that ended the last run came from, if the plan made it.
    pub fn origin(&self) -> Option<origin::Origin> {
        self.origin.get()
    }

    fn take_origin(&self) -> Option<origin::Origin> {
        self.origin.take()
    }

    fn set_origin(&self, origin: origin::Origin) {
        self.origin.set(Some(origin));
    }

    /// Whether the run that failed did so because a reader did.
    pub(crate) fn unreadable(&self) -> bool {
        self.unreadable.get()
    }

    /// The error of a reader that failed; a cancelled read is the run's.
    fn read_failed(&self, error: PackageError) -> ExecutionError {
        let cancelled = error == PackageError::cancelled();
        self.unreadable.set(!cancelled);
        ExecutionError(error.0.into())
    }

    /// Counts the rows that came before those the origin's row is among.
    fn shift_origin(&self, before: usize) {
        let origin = self.origin.get();
        self.origin.set(origin.map(|origin| origin::Origin {
            row: origin.row.map(|row| row + before),
            ..origin
        }));
    }

    /// Records where `message`, which ends the run, came from.
    fn blame(
        &self,
        plan: &Plan,
        nodes: impl IntoIterator<Item = NodeId>,
        values: &[Option<Value>],
        message: &Arc<str>,
    ) {
        let made_by_links = self.made_by_links(message);
        self.origin
            .set(origin::locate(plan, nodes, values, message, made_by_links));
    }

    /// Evaluates the node `id`, whose children have values.
    fn eval_into(
        &self,
        plan: &Plan,
        id: NodeId,
        values: &mut [Option<Value>],
        bound: &recurse::Placeholders,
    ) -> Result<(), ExecutionError> {
        if self.run.is_cancelled() {
            return Err(ExecutionError("cancelled".to_string()));
        }
        // A match that a filter takes in runs is left to it, with what is
        // computed of its rows.
        let left = slots(plan.kind(id)).iter().any(|slot| {
            values[slot.child.index()].is_none() && chunked::left_out(plan, slot.child)
        });
        let value = match plan.kind(id) {
            NodeKind::Match { .. } if chunked::fused(plan, id).is_some() => return Ok(()),
            NodeKind::Filter { input, .. } if left => self.filter_in_runs(plan, *input, values)?,
            _ if left => return Ok(()),
            NodeKind::Recurse { .. } => self.recurse(plan, id, values, bound)?,
            _ => self.eval(plan, id, values)?,
        };
        if self.checked {
            self.check(plan, id, &value);
        }
        values[id.index()] = Some(value);
        Ok(())
    }

    #[cfg(feature = "std")]
    fn check(&self, plan: &Plan, id: NodeId, value: &Value) {
        if let Some(problem) = crate::stdlib::conforms::conforms(value, plan.ty(id)) {
            panic!("{}: {problem}", kind_name(plan.kind(id)));
        }
    }

    #[cfg(not(feature = "std"))]
    fn check(&self, _plan: &Plan, _id: NodeId, _value: &Value) {}

    /// The nodes to evaluate for `root`: those it reads, not going into a
    /// node whose value is known.
    fn reachable_past_known(&self, plan: &Plan, root: NodeId) -> Vec<NodeId> {
        let mut seen = vec![false; plan.len()];
        let mut stack = vec![root];
        let mut reachable = Vec::new();
        while let Some(node) = stack.pop() {
            if self.known.contains_key(&node) || std::mem::replace(&mut seen[node.index()], true) {
                continue;
            }
            reachable.push(node);
            stack.extend(slots(plan.kind(node)).into_iter().map(|slot| slot.child));
        }
        reachable.sort_unstable();
        reachable
    }

    /// The value of one node, not a `recurse` or a placeholder, from those of
    /// its children in `values`.
    pub(crate) fn eval(
        &self,
        plan: &Plan,
        id: NodeId,
        values: &[Option<Value>],
    ) -> Result<Value, ExecutionError> {
        let child = |node: NodeId| -> &Value {
            values[node.index()]
                .as_ref()
                .expect("a child is evaluated before its parent")
        };
        let node = plan.node(id);
        let depth_of = |node: NodeId| list_depth(plan.ty(node));
        let output_depth = list_depth(&node.output_type);
        Ok(match &node.kind {
            NodeKind::Literal { value } => value.clone(),
            NodeKind::Scan { key, request } => {
                let source = self
                    .catalog
                    .get_source(key)
                    .unwrap_or_else(|| panic!("no catalog entry {key:?}"));
                self.scan(source, request)?
            }
            NodeKind::Link {
                producer,
                link,
                request,
            } => self.link(plan.ty(*producer), child(*producer), link, request)?,
            NodeKind::Lookup(lookup) => self.lookup(plan, id, lookup, values)?,
            NodeKind::Struct { fields } => {
                let columns: Vec<&Value> = fields.iter().map(|(_, f)| child(*f)).collect();
                apply_per_row(output_depth, &columns, false, &mut |row| {
                    Value::Struct(row.iter().map(|v| (*v).clone()).collect())
                })
            }
            NodeKind::Projection {
                input,
                value,
                depth,
            } => apply_per_row(
                *depth,
                &[child(*input), child(*value)],
                false,
                &mut |row| match row[0] {
                    Value::Null => Value::Null,
                    _ => row[1].clone(),
                },
            ),
            NodeKind::ListLiteral { elements, depth } => {
                let operands: Vec<&Value> = elements.iter().map(|e| child(*e)).collect();
                apply_per_row(*depth, &operands, false, &mut |row| {
                    Value::List(row.iter().map(|v| (*v).clone()).collect())
                })
            }
            NodeKind::FieldAccess {
                producer,
                field_name,
            } => {
                let index = struct_element(plan.ty(*producer))
                    .field_index(field_name)
                    .unwrap_or_else(|| panic!("no field {field_name:?}"));
                apply_per_row(
                    depth_of(*producer),
                    &[child(*producer)],
                    true,
                    &mut |row| match row[0] {
                        Value::Struct(fields) => fields[index].clone(),
                        other => panic!("field access on {other:?}"),
                    },
                )
            }
            NodeKind::Lift {
                producer,
                donor,
                zip_depth,
                depth,
            } => {
                let broadcast_depth = depth - zip_depth;
                apply_per_row(
                    *zip_depth,
                    &[child(*producer), child(*donor)],
                    false,
                    &mut |row| {
                        let value_row = row[0];
                        apply_per_row(broadcast_depth, &[row[1]], false, &mut |_| {
                            value_row.clone()
                        })
                    },
                )
            }
            NodeKind::Filter { input, predicate } => {
                let depth = depth_of(*predicate) - 1;
                apply_per_row(
                    depth,
                    &[child(*input), child(*predicate)],
                    true,
                    &mut |row| filter_row(row[0], row[1]),
                )
            }
            NodeKind::Match {
                target,
                donor,
                zip_depth,
                depth,
                on,
                within,
                rows,
            } => matching::eval(
                (child(*target), child(*donor)),
                (*zip_depth, *depth),
                &on.iter()
                    .map(|&(target, donor)| (child(target), child(donor)))
                    .collect::<Vec<_>>(),
                &matching::as_floats(plan, on),
                within.as_ref().map(|within| {
                    let bounds = within.bounds.iter();
                    let bounds = bounds.map(|&(how, bound)| (how, child(bound)));
                    (child(within.target), bounds.collect())
                }),
                rows,
            ),
            NodeKind::Target { link } => self.target(link)?,
            NodeKind::GroupBy { input, key } => {
                let kept = group_kept_fields(plan.ty(*input), &node.output_type);
                apply_per_row(
                    output_depth - 1,
                    &[child(*input), child(*key)],
                    true,
                    &mut |row| group_rows(row[0], row[1], &kept),
                )
            }
            NodeKind::Flatten { input } => {
                let context_depth = output_depth - 1;
                let axes = depth_of(*input) - context_depth;
                apply_per_row(context_depth, &[child(*input)], true, &mut |row| {
                    concatenate_axes(row[0], axes)
                })
            }
            NodeKind::Function {
                signature,
                arguments,
            } => {
                let kernel = &signature.signature().kernel;
                let skip = !signature.function.takes_null_and_error_elements;
                let operands: Vec<&Value> = arguments.iter().map(|a| child(*a)).collect();
                apply_per_row(output_depth, &operands, skip, &mut |row| {
                    attempt(kernel.call(row))
                })
            }
            NodeKind::Aggregate { signature, operand } => {
                let takes_error_elements = signature.declared_by.takes_error_elements();
                let kernel = &signature.kernel;
                apply_per_row(
                    plan.context_depth(id),
                    &[child(*operand)],
                    true,
                    &mut |row| match row[0] {
                        Value::List(elements) => {
                            if !takes_error_elements {
                                if let Some(error) = elements.iter().find(|e| is_error(e)) {
                                    return error.clone();
                                }
                            }
                            attempt(kernel.call(elements))
                        }
                        other => panic!("aggregate of {other:?}"),
                    },
                )
            }
            NodeKind::Cast {
                operand,
                conversion,
                cast_if,
                depth,
            } => {
                let target = strip(&node.output_type, *depth);
                let source = strip(plan.ty(*operand), *depth);
                // Without a conversion, structs may still take a common type.
                let conforms =
                    conversion.is_none() && !same_kind(element_kind(source), element_kind(target));
                apply_per_row(*depth, &[child(*operand)], false, &mut |row| {
                    if conforms {
                        return conform(row[0], source, target);
                    }
                    cast_whole(row[0], conversion.as_ref(), target, *cast_if)
                })
            }
            NodeKind::Coalesce { value, fallback } => apply_per_row(
                output_depth,
                &[child(*value), child(*fallback)],
                false,
                &mut |row| match row[0] {
                    Value::Null => row[1].clone(),
                    value => value.clone(),
                },
            ),
            NodeKind::Dynamic(node_) => dynamic::eval(plan, node_, &node.output_type, values),
            NodeKind::StructType { names, .. } => {
                let operands: Vec<&Value> = slots(&node.kind)
                    .iter()
                    .map(|slot| child(slot.child))
                    .collect();
                apply_per_row(output_depth, &operands, true, &mut |row| {
                    dynamic::struct_type(names, row)
                })
            }
            NodeKind::Apply {
                operation,
                arguments,
                depth,
            } => {
                let arguments: Vec<&Value> = arguments.iter().map(|a| child(*a)).collect();
                apply_per_row(*depth, &arguments, false, &mut |row| {
                    ops::apply(operation, row)
                })
            }
            NodeKind::Placeholder | NodeKind::Recurse { .. } => {
                panic!(
                    "{} is evaluated by the node that runs it",
                    kind_name(&node.kind)
                )
            }
            NodeKind::HasValue { operand } => apply_per_row(
                output_depth,
                &[child(*operand)],
                false,
                &mut |row| match row[0] {
                    Value::Error(_) => row[0].clone(),
                    Value::Null => Value::Bool(false),
                    _ => Value::Bool(true),
                },
            ),
        })
    }
}

// --- Casts ---------------------------------------------------------------------

/// An error value for the first null, at the value or at a list level inside
/// it, where `target`, the type of `value`, has no `?`.
pub(crate) fn first_absent(value: &Value, target: &NqlType) -> Option<Value> {
    match value {
        Value::Null if target.optional => None,
        Value::Null => Some(Value::Error(Arc::from(format!(
            "'{}' is not optional, but found null",
            type_syntax(target)
        )))),
        Value::Error(_) => None,
        _ => match &target.kind {
            Kind::List(list) => {
                let Value::List(items) = value else {
                    panic!("a list type's value is {value:?}");
                };
                items.iter().find_map(|item| first_absent(item, &list.item))
            }
            _ => None,
        },
    }
}

/// `value`, of `from`, as a value of the common type `to`: each primitive
/// under its lists and structs converted to the one there.
fn conform(value: &Value, from: &NqlType, to: &NqlType) -> Value {
    if matches!(value, Value::Null | Value::Error(_)) {
        return value.clone();
    }
    match (value, &from.kind, &to.kind) {
        (Value::List(items), Kind::List(from), Kind::List(to)) => Value::List(
            items
                .iter()
                .map(|item| conform(item, &from.item, &to.item))
                .collect(),
        ),
        (Value::Struct(values), Kind::Struct(from), Kind::Struct(to)) => Value::Struct(
            values
                .iter()
                .zip(from.fields.iter().zip(&to.fields))
                .map(|(value, (from, to))| conform(value, &from.ty, &to.ty))
                .collect(),
        ),
        (_, Kind::Primitive(from), Kind::Primitive(to)) if from != to => {
            let conversion = Conversion::derived(from, to).expect("a common type");
            attempt(conversion.apply(value))
        }
        _ => value.clone(),
    }
}

/// The value cast to `target` as a whole. A null where `target` has no `?`, at
/// the value or at a list level inside it, fails the value; so does an element
/// that `conversion` does not convert. Without a conversion the elements are
/// kept. A failed value is its error value, or null under `cast_if`. A value
/// that holds an error value is that error value when there is a conversion.
pub(crate) fn cast_whole(
    whole: &Value,
    conversion: Option<&Conversion>,
    target: &NqlType,
    cast_if: bool,
) -> Value {
    // An error value that is the whole value stays.
    if is_error(whole) {
        return whole.clone();
    }

    // A value that holds an error value is that error value, when converted.
    if conversion.is_some() {
        if let Some(message) = first_error(whole) {
            return Value::Error(message.clone());
        }
    }

    // A null where the target has no `?` fails the value.
    if let Some(failure) = first_absent(whole, target) {
        return if cast_if { Value::Null } else { failure };
    }

    // Without a conversion the value is kept.
    let Some(conversion) = conversion else {
        return whole.clone();
    };

    // Each element converted; a failure anywhere fails the whole value.
    let converted = apply_per_row(cardinality_of(target).len(), &[whole], true, &mut |row| {
        attempt(conversion.apply(row[0]))
    });
    match first_error(&converted) {
        Some(_) if cast_if => Value::Null,
        Some(message) => Value::Error(message.clone()),
        None => converted,
    }
}

fn kind_name(kind: &NodeKind) -> &'static str {
    match kind {
        NodeKind::Literal { .. } => "LiteralNode",
        NodeKind::Struct { .. } => "StructNode",
        NodeKind::Projection { .. } => "ProjectionNode",
        NodeKind::ListLiteral { .. } => "ListLiteralNode",
        NodeKind::FieldAccess { .. } => "FieldAccessNode",
        NodeKind::Lift { .. } => "LiftNode",
        NodeKind::Filter { .. } => "FilterNode",
        NodeKind::Match { .. } => "MatchNode",
        NodeKind::Target { .. } => "TargetNode",
        NodeKind::GroupBy { .. } => "GroupByNode",
        NodeKind::Flatten { .. } => "FlattenNode",
        NodeKind::Scan { .. } => "ScanNode",
        NodeKind::Link { .. } => "LinkNode",
        NodeKind::Lookup(_) => "LookupNode",
        NodeKind::Function { .. } => "FunctionNode",
        NodeKind::Aggregate { .. } => "AggregateNode",
        NodeKind::Cast { .. } => "CastNode",
        NodeKind::Coalesce { .. } => "CoalesceNode",
        NodeKind::HasValue { .. } => "HasValueNode",
        NodeKind::Dynamic(_) => "DynamicNode",
        NodeKind::StructType { .. } => "StructTypeNode",
        NodeKind::Apply { .. } => "ApplyNode",
        NodeKind::Placeholder => "PlaceholderNode",
        NodeKind::Recurse { .. } => "RecurseNode",
    }
}

// --- Error values ------------------------------------------------------------

fn is_error(value: &Value) -> bool {
    matches!(value, Value::Error(_))
}

/// The first of `values` that is itself an error value, not looking inside
/// structs or lists.
fn error_among<'v>(values: &[&'v Value]) -> Option<&'v Value> {
    values.iter().copied().find(|value| is_error(value))
}

/// The message of the first error value in `value`, walking struct fields
/// and list elements in order.
pub fn first_error(value: &Value) -> Option<&Arc<str>> {
    match value {
        Value::Error(message) => Some(message),
        Value::Struct(items) | Value::List(items) => items.iter().find_map(first_error),
        Value::Object(object) => object.iter().find_map(|(_, value)| first_error(value)),
        _ => None,
    }
}

/// The value of a kernel's result: its `Err` is an error value.
pub(crate) fn attempt(result: Result<Value, String>) -> Value {
    match result {
        Ok(value) => value,
        Err(message) => Value::Error(Arc::from(message)),
    }
}

// --- Per row and per element --------------------------------------------------

/// Applies `function` once per row of the first `depth` axes that `values`
/// share: walks those list levels of all `values` in parallel and calls
/// `function` with what each holds at that row, keeping the levels around the
/// results. At depth 0 it is `function(values)`. Where one of the `values`
/// has an error value instead of a list on the way, the result there is that
/// error: its rows are unknown. Otherwise, where one has a null list, the
/// result there is null: a row that does not exist computes nothing. With
/// `skip_nulls_and_errors` the rows themselves are checked the same way, so
/// `function` sees only present values.
fn apply_per_row<'a>(
    depth: usize,
    values: &[&'a Value],
    skip_nulls_and_errors: bool,
    function: &mut dyn FnMut(&[&'a Value]) -> Value,
) -> Value {
    if depth == 0 && !skip_nulls_and_errors {
        return function(values);
    }
    if let Some(error) = error_among(values) {
        return error.clone();
    }
    if values.iter().any(|value| matches!(value, Value::Null)) {
        return Value::Null;
    }
    if depth == 0 {
        return function(values);
    }
    let lists: Vec<&'a Vec<Value>> = values
        .iter()
        .map(|value| match value {
            Value::List(items) => items,
            other => panic!("expected a list at depth {depth}, got {other:?}"),
        })
        .collect();
    let length = lists[0].len();
    assert!(
        lists.iter().all(|list| list.len() == length),
        "lists of different lengths at depth {depth}"
    );
    let rows = (0..length)
        .map(|index| {
            let row: Vec<&'a Value> = lists.iter().map(|list| &list[index]).collect();
            apply_per_row(depth - 1, &row, skip_nulls_and_errors, function)
        })
        .collect();
    Value::List(rows)
}

// --- Filter -------------------------------------------------------------------

/// The elements of `elements` whose `keeps` entry is true; an element that is
/// an error value is kept or dropped like any other; a `keeps` that is an
/// error value, or holds one, makes the list that error.
fn filter_row(elements: &Value, keeps: &Value) -> Value {
    if let Some(error) = error_among(&[elements, keeps]) {
        return error.clone();
    }
    let (Value::List(elements), Value::List(keeps)) = (elements, keeps) else {
        panic!("filter of {elements:?} by {keeps:?}");
    };
    if let Some(error) = keeps.iter().find(|keep| is_error(keep)) {
        return error.clone();
    }
    assert_eq!(
        elements.len(),
        keeps.len(),
        "filter lists of different lengths"
    );
    let kept = elements
        .iter()
        .zip(keeps)
        // A row whose condition is null is not kept.
        .filter(|(_, keep)| match keep {
            Value::Bool(keep) => *keep,
            Value::Null => false,
            other => panic!("a filter predicate holds {other:?}"),
        })
        .map(|(element, _)| element.clone())
        .collect();
    Value::List(kept)
}

// --- Group --------------------------------------------------------------------

/// The positions of the input struct's fields that a GroupByNode keeps in
/// `value` rows: those its output's `value` type lists.
pub(crate) fn group_kept_fields(input_type: &NqlType, output_type: &NqlType) -> Vec<usize> {
    let input_struct = struct_element(input_type);
    let output_struct = struct_element(output_type);
    let value_type = &output_struct.get_field("value").ty;
    let value_struct = struct_element(value_type);
    input_struct
        .fields
        .iter()
        .enumerate()
        .filter(|(_, field)| value_struct.has_field(&field.name))
        .map(|(index, _)| index)
        .collect()
}

/// Groups the rows by their keys, in order of first occurrence, each group
/// `{key, value}`; the key shown is the first one seen. A `row_keys` that
/// holds an error value makes the groups that error; a row that is an error
/// value joins its key's group as it is.
fn group_rows(rows: &Value, row_keys: &Value, kept: &[usize]) -> Value {
    if let Some(error) = error_among(&[rows, row_keys]) {
        return error.clone();
    }
    let (Value::List(rows), Value::List(row_keys)) = (rows, row_keys) else {
        panic!("group of {rows:?} by {row_keys:?}");
    };
    if let Some(error) = row_keys.iter().find_map(first_error) {
        return Value::Error(error.clone());
    }
    assert_eq!(
        rows.len(),
        row_keys.len(),
        "group lists of different lengths"
    );
    let mut index_of: HashMap<ValueKey, usize> = HashMap::new();
    let mut groups: Vec<(&Value, Vec<Value>)> = Vec::new();
    for (row, row_key) in rows.iter().zip(row_keys) {
        assert!(
            matches!(row_key, Value::Struct(_)),
            "a group key is {row_key:?}"
        );
        let value_row = match row {
            Value::Error(_) => row.clone(),
            Value::Struct(fields) => {
                Value::Struct(kept.iter().map(|&index| fields[index].clone()).collect())
            }
            other => panic!("a group row is {other:?}"),
        };
        let index = *index_of.entry(ValueKey::exact(row_key)).or_insert_with(|| {
            groups.push((row_key, Vec::new()));
            groups.len() - 1
        });
        groups[index].1.push(value_row);
    }
    Value::List(
        groups
            .into_iter()
            .map(|(key, members)| Value::Struct(vec![key.clone(), Value::List(members)]))
            .collect(),
    )
}

// --- Flatten ------------------------------------------------------------------

/// Concatenates `depth` nested list levels into one row-major list. Empty and
/// null nested lists contribute no elements; a nested list that is an error
/// value makes the whole result that error.
fn concatenate_axes(value: &Value, depth: usize) -> Value {
    assert!(depth >= 1, "concatenating no axes");
    if is_error(value) {
        return value.clone();
    }
    let Value::List(items) = value else {
        panic!("concatenating {value:?}");
    };
    if depth == 1 {
        return value.clone();
    }
    let mut elements = Vec::new();
    for item in items {
        if matches!(item, Value::Null) {
            continue;
        }
        match concatenate_axes(item, depth - 1) {
            error @ Value::Error(_) => return error,
            Value::List(inner) => elements.extend(inner),
            other => panic!("concatenated to {other:?}"),
        }
    }
    Value::List(elements)
}
