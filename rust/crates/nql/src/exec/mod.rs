//! The executor: a port of `python/nql/exec/executor.py`.
//!
//! It evaluates the nodes reachable from the root, in id order (children
//! before parents), into a vector of values; a node's value is computed from
//! its children's. An error value is an ordinary value that nodes pass
//! along; the query raises one only if its result holds it.

mod json;

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::sync::Arc;

use crate::error::ExecutionError;
use crate::plan::catalog::SchemaCatalog;
use crate::plan::functions::BinaryKernel;
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::plan::slots::post_order;
use crate::types::ty::{struct_element, NqlType};
use crate::types::value::Value;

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
}

impl<'a> Executor<'a> {
    pub fn new(catalog: &'a SchemaCatalog) -> Executor<'a> {
        Executor {
            catalog,
            checked: false,
        }
    }

    /// An executor that asserts, after each node, that its value conforms to
    /// its type (`tests/type_checked_executor.py`).
    pub fn checked(mut self) -> Executor<'a> {
        self.checked = true;
        self
    }

    /// The value of `root`; if it holds error values, the first of them
    /// (walking struct fields in type order and list elements in order) is
    /// the `ExecutionError`. Error values the value does not hold are never
    /// raised.
    pub fn execute(&self, plan: &Plan, root: NodeId) -> Result<Value, ExecutionError> {
        let mut reachable = post_order(plan, root);
        reachable.sort_unstable();
        let mut values: Vec<Option<Value>> = vec![None; plan.len()];
        for id in reachable {
            let value = self.eval(plan, id, &values);
            if self.checked {
                if let Some(problem) = crate::stdlib::conforms::conforms(&value, plan.ty(id)) {
                    panic!("{}: {problem}", kind_name(plan.kind(id)));
                }
            }
            values[id.index()] = Some(value);
        }
        let value = values[root.index()].take().expect("the root was evaluated");
        match first_error(&value) {
            Some(message) => Err(ExecutionError(message.to_string())),
            None => Ok(value),
        }
    }

    fn eval(&self, plan: &Plan, id: NodeId, values: &[Option<Value>]) -> Value {
        let child = |node: NodeId| -> &Value {
            values[node.index()]
                .as_ref()
                .expect("a child is evaluated before its parent")
        };
        let node = plan.node(id);
        let depth_of = |node: NodeId| plan.ty(node).cardinality.len();
        match &node.kind {
            NodeKind::Literal { value } => value.clone(),
            NodeKind::Scan { key } => self
                .catalog
                .get_value(key)
                .unwrap_or_else(|| panic!("no catalog entry {key:?}"))
                .clone(),
            NodeKind::Projection { fields, input } => match input {
                None => Value::Struct(fields.iter().map(|(_, f)| child(*f).clone()).collect()),
                Some(input) => {
                    let mut operands: Vec<&Value> = vec![child(*input)];
                    operands.extend(fields.iter().map(|(_, f)| child(*f)));
                    apply_per_row(node.output_type.cardinality.len(), &operands, &mut |row| {
                        Value::Struct(row[1..].iter().map(|v| (*v).clone()).collect())
                    })
                }
            },
            NodeKind::ListLiteral { elements, depth } => {
                let operands: Vec<&Value> = elements.iter().map(|e| child(*e)).collect();
                apply_per_row(*depth, &operands, &mut |row| {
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
                    &mut |row| match row[0] {
                        Value::Null => Value::Null,
                        Value::Error(_) => row[0].clone(),
                        Value::Struct(fields) => fields[index].clone(),
                        other => panic!("field access on {other:?}"),
                    },
                )
            }
            NodeKind::Lift {
                producer,
                donor,
                zip_depth,
            } => {
                let broadcast_depth = depth_of(*donor) - zip_depth;
                apply_per_row(*zip_depth, &[child(*producer), child(*donor)], &mut |row| {
                    let value_row = row[0];
                    apply_per_row(broadcast_depth, &[row[1]], &mut |_| value_row.clone())
                })
            }
            NodeKind::Filter { input, predicate } => {
                let depth = depth_of(*predicate) - 1;
                apply_per_row(depth, &[child(*input), child(*predicate)], &mut |row| {
                    filter_row(row[0], row[1])
                })
            }
            NodeKind::GroupBy { input, key } => {
                let kept = group_kept_fields(plan.ty(*input), &node.output_type);
                let depth = node.output_type.cardinality.len() - 1;
                apply_per_row(depth, &[child(*input), child(*key)], &mut |row| {
                    group_rows(row[0], row[1], &kept)
                })
            }
            NodeKind::Flatten { input } => {
                let context_depth = node.output_type.cardinality.len() - 1;
                let axes = depth_of(*input) - context_depth;
                apply_per_row(context_depth, &[child(*input)], &mut |row| {
                    concatenate_axes(row[0], axes)
                })
            }
            NodeKind::BinaryExpr {
                signature,
                left,
                right,
            } => {
                let kernel = signature.signature().kernel;
                let takes_nulls = signature.op.takes_nulls;
                if takes_nulls {
                    logical_pointwise(child(*left), child(*right), kernel)
                } else {
                    per_element(&[child(*left), child(*right)], &|operands| {
                        kernel(operands[0], operands[1])
                    })
                }
            }
            NodeKind::UnaryExpr { signature, operand } => {
                let kernel = signature.signature().kernel;
                per_element(&[child(*operand)], &|operands| kernel(operands[0]))
            }
            NodeKind::Aggregate { signature, operand } => {
                let takes_error_elements = signature.declared_by.takes_error_elements();
                let kernel = signature.kernel;
                apply_per_row(
                    plan.context_depth(id),
                    &[child(*operand)],
                    &mut |row| match row[0] {
                        Value::Error(_) => row[0].clone(),
                        Value::List(elements) => {
                            if !takes_error_elements {
                                if let Some(error) = elements.iter().find(|e| is_error(e)) {
                                    return error.clone();
                                }
                            }
                            attempt(kernel(elements))
                        }
                        other => panic!("aggregate of {other:?}"),
                    },
                )
            }
            NodeKind::Cast {
                operand,
                conversion,
                ..
            } => {
                let apply = conversion.apply;
                per_element(&[child(*operand)], &|operands| apply(operands[0]))
            }
            NodeKind::Coalesce { value, fallback } => apply_per_row(
                node.output_type.cardinality.len(),
                &[child(*value), child(*fallback)],
                &mut |row| match row[0] {
                    Value::Null => row[1].clone(),
                    value => value.clone(),
                },
            ),
            NodeKind::HasValue { operand } => apply_per_row(
                node.output_type.cardinality.len(),
                &[child(*operand)],
                &mut |row| match row[0] {
                    Value::Error(_) => row[0].clone(),
                    Value::Null => Value::Bool(false),
                    _ => Value::Bool(true),
                },
            ),
            NodeKind::AssertPresent { operand, depth } => {
                apply_per_row(*depth, &[child(*operand)], &mut |row| match row[0] {
                    Value::Null => Value::Error(Arc::from("'!' found null")),
                    value => value.clone(),
                })
            }
        }
    }
}

fn kind_name(kind: &NodeKind) -> &'static str {
    match kind {
        NodeKind::Literal { .. } => "LiteralNode",
        NodeKind::Projection { .. } => "ProjectionNode",
        NodeKind::ListLiteral { .. } => "ListLiteralNode",
        NodeKind::FieldAccess { .. } => "FieldAccessNode",
        NodeKind::Lift { .. } => "LiftNode",
        NodeKind::Filter { .. } => "FilterNode",
        NodeKind::GroupBy { .. } => "GroupByNode",
        NodeKind::Flatten { .. } => "FlattenNode",
        NodeKind::Scan { .. } => "ScanNode",
        NodeKind::BinaryExpr { .. } => "BinaryExprNode",
        NodeKind::UnaryExpr { .. } => "UnaryExprNode",
        NodeKind::Aggregate { .. } => "AggregateNode",
        NodeKind::Cast { .. } => "CastNode",
        NodeKind::Coalesce { .. } => "CoalesceNode",
        NodeKind::HasValue { .. } => "HasValueNode",
        NodeKind::AssertPresent { .. } => "AssertPresentNode",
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
        _ => None,
    }
}

/// The value of a kernel's result: its `Err` is an error value.
fn attempt(result: Result<Value, String>) -> Value {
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
/// result there is null: a row that does not exist computes nothing.
fn apply_per_row<'a>(
    depth: usize,
    values: &[&'a Value],
    function: &mut dyn FnMut(&[&'a Value]) -> Value,
) -> Value {
    if depth == 0 {
        return function(values);
    }
    if let Some(error) = error_among(values) {
        return error.clone();
    }
    if values.iter().any(|value| matches!(value, Value::Null)) {
        return Value::Null;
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
            apply_per_row(depth - 1, &row, function)
        })
        .collect();
    Value::List(rows)
}

/// Applies a scalar kernel pointwise over operands of the same cardinality
/// (`kernels.py`'s `per_element`): an error operand, a list as a whole or an
/// element, gives that error; otherwise a null operand gives null; lists are
/// walked in parallel; a failing kernel gives an error value.
fn per_element(operands: &[&Value], scalar: &dyn Fn(&[&Value]) -> Result<Value, String>) -> Value {
    if let Some(error) = error_among(operands) {
        return error.clone();
    }
    if operands
        .iter()
        .any(|operand| matches!(operand, Value::Null))
    {
        return Value::Null;
    }
    if operands
        .iter()
        .all(|operand| matches!(operand, Value::List(_)))
    {
        let lists: Vec<&Vec<Value>> = operands
            .iter()
            .map(|operand| match operand {
                Value::List(items) => items,
                _ => unreachable!(),
            })
            .collect();
        return Value::List(zip_lists(&lists, |elements| per_element(elements, scalar)));
    }
    assert!(
        !operands
            .iter()
            .any(|operand| matches!(operand, Value::List(_))),
        "operands of different cardinalities: {operands:?}"
    );
    attempt(scalar(operands))
}

/// Calls `f` on the elements at each position of `lists`, which have one length.
fn zip_lists(lists: &[&Vec<Value>], mut f: impl FnMut(&[&Value]) -> Value) -> Vec<Value> {
    let length = lists[0].len();
    assert!(
        lists.iter().all(|list| list.len() == length),
        "lists of different lengths"
    );
    (0..length)
        .map(|index| {
            let row: Vec<&Value> = lists.iter().map(|list| &list[index]).collect();
            f(&row)
        })
        .collect()
}

/// `and` / `or` pointwise (`builtins.py`'s `_logical`): lists are walked in
/// parallel; a list that is null or an error as a whole against a list gives
/// the error, else null, since its elements are unknown; the kernel decides
/// on scalars, null and error operands included.
fn logical_pointwise(a: &Value, b: &Value, kernel: BinaryKernel) -> Value {
    match (a, b) {
        (Value::List(x), Value::List(y)) => Value::List(zip_lists(&[x, y], |row| {
            logical_pointwise(row[0], row[1], kernel)
        })),
        (Value::List(_), other) | (other, Value::List(_)) => {
            if is_error(other) {
                other.clone()
            } else {
                assert!(
                    matches!(other, Value::Null),
                    "a list against {other:?} in a logical operator"
                );
                Value::Null
            }
        }
        _ => attempt(kernel(a, b)),
    }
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
        .filter(|(_, keep)| match keep {
            Value::Bool(keep) => *keep,
            other => panic!("a filter predicate holds {other:?}"),
        })
        .map(|(element, _)| element.clone())
        .collect();
    Value::List(kept)
}

// --- Group --------------------------------------------------------------------

/// The positions of the input struct's fields that a GroupByNode keeps in
/// `value` rows: those its output's `value` type lists.
fn group_kept_fields(input_type: &NqlType, output_type: &NqlType) -> Vec<usize> {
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

/// A hashable form of a key value, equal exactly when the values are equal:
/// structs compare field by field, lists element by element in order, `0.0`
/// and `-0.0` are equal, and every NaN equals every NaN (decision 10).
#[derive(PartialEq, Eq, Hash)]
enum Frozen {
    Null,
    Bool(bool),
    Int(i64),
    Float(u64),
    Text(Arc<str>),
    Struct(Vec<Frozen>),
    List(Vec<Frozen>),
}

fn frozen(value: &Value) -> Frozen {
    match value {
        Value::Null => Frozen::Null,
        Value::Bool(b) => Frozen::Bool(*b),
        Value::Int(n) => Frozen::Int(*n),
        Value::Float(x) if x.is_nan() => Frozen::Float(f64::NAN.to_bits()),
        Value::Float(x) if *x == 0.0 => Frozen::Float(0.0f64.to_bits()),
        Value::Float(x) => Frozen::Float(x.to_bits()),
        Value::Text(text) => Frozen::Text(text.clone()),
        Value::Struct(fields) => Frozen::Struct(fields.iter().map(frozen).collect()),
        Value::List(items) => Frozen::List(items.iter().map(frozen).collect()),
        Value::Error(_) => panic!("an error value in a group key"),
    }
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
    let mut index_of: HashMap<Frozen, usize> = HashMap::new();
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
        let index = *index_of.entry(frozen(row_key)).or_insert_with(|| {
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
