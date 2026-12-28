//! The in-memory executor: a port of `python/nql/exec/executor.py`.
//!
//! It evaluates the nodes reachable from the root, children before parents, so
//! a node shared by several parents is evaluated once. An error value is an
//! ordinary value that nodes pass along; the query raises one only if its
//! result holds it.

mod group;
mod json;

#[cfg(test)]
mod tests;

use crate::error::ExecutionError;
use crate::plan::catalog::{Conversion, SchemaCatalog, TypeCatalog};
use crate::plan::node::{NodeId, NodeKind, Plan};
use crate::plan::slots::post_order;
use crate::types::nql_type::NqlType;
use crate::types::value::{ErrorValue, Scalar, Value, conforms, error_among};

pub use json::format_result_json;

/// Runs plans against a schema catalog.
pub struct Executor<'a> {
    catalog: &'a SchemaCatalog,
    /// Set in checked mode: says how each primitive's values are held.
    checked: Option<&'a dyn TypeCatalog>,
}

impl<'a> Executor<'a> {
    pub fn new(catalog: &'a SchemaCatalog) -> Executor<'a> {
        Executor {
            catalog,
            checked: None,
        }
    }

    /// An executor that also checks every node's value against the node's
    /// type, and panics where it does not conform
    /// (`python/tests/type_checked_executor.py`).
    pub fn checked(catalog: &'a SchemaCatalog, types: &'a dyn TypeCatalog) -> Executor<'a> {
        Executor {
            catalog,
            checked: Some(types),
        }
    }

    /// The value of `root`; if it holds error values, the first of them
    /// (walking struct fields and list elements in order) is the error. Error
    /// values the value does not hold are never raised.
    pub fn execute(&self, plan: &Plan, root: NodeId) -> Result<Value, ExecutionError> {
        // Each node's value, from its children's.
        let mut values: Vec<Option<Value>> = vec![None; plan.len()];
        for id in post_order(plan, root) {
            let value = self.eval(plan, id, &values);
            if let Some(types) = self.checked {
                check(plan, id, &value, types);
            }
            values[id.index()] = Some(value);
        }

        // Raise the error the result holds, if any.
        let value = values[root.index()].take().expect("the root was evaluated");
        match value.first_error() {
            Some(error) => Err(ExecutionError(error.message.to_string())),
            None => Ok(value),
        }
    }

    /// The result of `root` as a description writes it
    /// ([`format_result_json`]), or the execution error.
    pub fn describe(&self, plan: &Plan, root: NodeId) -> Result<String, ExecutionError> {
        let value = self.execute(plan, root)?;
        Ok(format_result_json(&value, plan.output_type(root)))
    }

    /// The value of node `id`; `values` holds those of its children.
    fn eval(&self, plan: &Plan, id: NodeId, values: &[Option<Value>]) -> Value {
        let value_of = |child: NodeId| -> &Value {
            values[child.index()]
                .as_ref()
                .expect("a child is evaluated before its parent")
        };
        let type_of = |node: NodeId| -> &NqlType { plan.output_type(node) };
        let output_type = type_of(id);
        match plan.kind(id) {
            NodeKind::Literal { value } => Value::Scalar(value.clone()),
            NodeKind::Scan { key } => self
                .catalog
                .get_value(key)
                .unwrap_or_else(|| panic!("no catalog entry '{key}'"))
                .clone(),
            NodeKind::Struct { fields } => {
                let columns: Vec<&Value> = fields.iter().map(|(_, f)| value_of(*f)).collect();
                apply_per_row(output_type.depth(), &columns, &mut |row| {
                    Value::Struct(row.iter().map(|&value| value.clone()).collect())
                })
            }
            NodeKind::Projection {
                input,
                value,
                depth,
            } => project(value_of(*input), value_of(*value), *depth),
            NodeKind::ListLiteral { elements, depth } => {
                let elements: Vec<&Value> = elements.iter().map(|e| value_of(*e)).collect();
                apply_per_row(*depth, &elements, &mut |row| {
                    Value::List(row.iter().map(|&value| value.clone()).collect())
                })
            }
            NodeKind::FieldAccess {
                producer,
                field_name,
            } => {
                let producer_type = type_of(*producer);
                let index = producer_type
                    .struct_element()
                    .field_index(field_name)
                    .unwrap_or_else(|| panic!("no field '{field_name}'"));
                field_access(value_of(*producer), index, producer_type.depth())
            }
            NodeKind::Lift {
                producer,
                donor,
                zip_depth,
                depth,
            } => lift(
                value_of(*producer),
                value_of(*donor),
                *zip_depth,
                depth - zip_depth,
            ),
            NodeKind::Filter { input, predicate } => filter(
                value_of(*input),
                value_of(*predicate),
                type_of(*predicate).depth() - 1,
            ),
            NodeKind::GroupBy { input, key } => {
                let kept = group::kept_fields(type_of(*input), output_type);
                group::group_by(
                    value_of(*input),
                    value_of(*key),
                    &kept,
                    output_type.depth() - 1,
                )
            }
            NodeKind::Flatten { input } => flatten(
                value_of(*input),
                output_type.depth() - 1,
                type_of(*input).depth(),
            ),
            NodeKind::Function {
                signature,
                arguments,
            } => {
                let kernel = signature.signature().kernel;
                let arguments: Vec<&Value> = arguments.iter().map(|a| value_of(*a)).collect();
                let mut call = |row: &[&Value]| attempt(kernel(row));
                if signature.op().takes_null_and_error_elements {
                    apply_per_row(output_type.depth(), &arguments, &mut call)
                } else {
                    apply_per_present_row(output_type.depth(), &arguments, &mut call)
                }
            }
            NodeKind::Aggregate { signature, operand } => {
                let kernel = signature.kernel;
                let takes_error_elements = signature.declared_by.takes_error_elements();
                // Once per row of K, the elements of the list there.
                apply_per_present_row(plan.context_depth(id), &[value_of(*operand)], &mut |row| {
                    let elements = list_of(row[0]);
                    let error = (!takes_error_elements).then(|| error_among(elements));
                    match error.flatten() {
                        Some(error) => Value::Error(error.clone()),
                        None => attempt(kernel(elements)),
                    }
                })
            }
            NodeKind::Cast {
                operand,
                conversion,
                ..
            } => cast(value_of(*operand), conversion, output_type.depth()),
            NodeKind::Coalesce { value, fallback } => apply_per_row(
                output_type.depth(),
                &[value_of(*value), value_of(*fallback)],
                &mut |row| coalesce(row[0], row[1]),
            ),
            NodeKind::HasValue { operand } => {
                apply_per_row(output_type.depth(), &[value_of(*operand)], &mut |row| {
                    has_value(row[0])
                })
            }
            NodeKind::AssertPresent { operand, depth } => {
                apply_per_row(*depth, &[value_of(*operand)], &mut |row| {
                    assert_present(row[0])
                })
            }
        }
    }
}

/// Panics if `value`, computed by node `id`, is not of the node's type.
fn check(plan: &Plan, id: NodeId, value: &Value, types: &dyn TypeCatalog) {
    let representation = |primitive: &_| types.representation(primitive);
    if let Err(problem) = conforms(value, plan.output_type(id), &representation) {
        panic!("{id:?} = {:?}: {problem}", plan.kind(id));
    }
}

// --- Error values ------------------------------------------------------------

fn error_value(message: &str) -> Value {
    Value::Error(ErrorValue {
        message: message.into(),
    })
}

/// The value of a kernel's result: its `Err` is an error value.
fn attempt(result: Result<Value, String>) -> Value {
    match result {
        Ok(value) => value,
        Err(message) => error_value(&message),
    }
}

/// What `values` give instead of a result when one of them has none: the first
/// that is an error value, else null if one is null.
fn absent(values: &[&Value]) -> Option<Value> {
    let error = values.iter().find(|value| matches!(value, Value::Error(_)));
    if let Some(&error) = error {
        return Some(error.clone());
    }
    let has_null = values.iter().any(|value| matches!(value, Value::Null));
    has_null.then_some(Value::Null)
}

// --- Per row -----------------------------------------------------------------

/// The elements of a value that is a list.
fn list_of(value: &Value) -> &[Value] {
    match value {
        Value::List(elements) => elements,
        other => panic!("expected a list, got {other:?}"),
    }
}

/// Applies `function` once per row of the first `depth` axes that `values`
/// share: walks those list levels of all `values` in parallel and calls
/// `function` with what each holds at that row, keeping the levels around the
/// results. At depth 0 it is `function(values)`. Where one of the `values`
/// has an error value instead of a list on the way, the result there is that
/// error: its rows are unknown. Otherwise, where one has a null list, the
/// result there is null: a row that does not exist computes nothing.
fn apply_per_row<'v>(
    depth: usize,
    values: &[&'v Value],
    function: &mut impl FnMut(&[&'v Value]) -> Value,
) -> Value {
    if depth == 0 {
        return function(values);
    }
    if let Some(result) = absent(values) {
        return result;
    }

    // The lists, which have one length.
    let lists: Vec<&'v [Value]> = values.iter().map(|&value| list_of(value)).collect();
    let length = lists.first().expect("rows come from some value").len();
    assert!(
        lists.iter().all(|list| list.len() == length),
        "lists of different lengths at depth {depth}"
    );

    // One row at a time, in one buffer.
    let mut row: Vec<&'v Value> = Vec::with_capacity(lists.len());
    let results = (0..length).map(|index| {
        row.clear();
        row.extend(lists.iter().map(|list| &list[index]));
        apply_per_row(depth - 1, &row, function)
    });
    Value::List(results.collect())
}

/// [`apply_per_row`], where a row that holds an error value or a null gives
/// that instead, so `function` sees only present values.
fn apply_per_present_row<'v>(
    depth: usize,
    values: &[&'v Value],
    function: &mut impl FnMut(&[&'v Value]) -> Value,
) -> Value {
    apply_per_row(depth, values, &mut |row| {
        absent(row).unwrap_or_else(|| function(row))
    })
}

// --- Nodes -------------------------------------------------------------------

fn field_access(value: &Value, index: usize, depth: usize) -> Value {
    apply_per_present_row(depth, &[value], &mut |row| match row[0] {
        Value::Struct(fields) => fields[index].clone(),
        other => panic!("field access on {other:?}"),
    })
}

/// The value `value` has in each row of the first `depth` axes of `input`.
/// Where the input has an error value or a null list on the way to a row, so
/// does the result. Where the input's row is null, the result is null,
/// whatever `value` holds there; an error value in the input's row matters only
/// where `value` reads it.
fn project(input: &Value, value: &Value, depth: usize) -> Value {
    apply_per_row(depth, &[input, value], &mut |row| match row[0] {
        Value::Null => Value::Null,
        _ => row[1].clone(),
    })
}

/// Pairs `value` with `donor` over their first `zip_depth` levels, then
/// repeats it over the donor's next `broadcast_depth` levels
/// (`NodeKind::Lift`). The rest of `value` is kept as the inner value.
fn lift(value: &Value, donor: &Value, zip_depth: usize, broadcast_depth: usize) -> Value {
    apply_per_row(zip_depth, &[value, donor], &mut |row| {
        let value_row = row[0];
        apply_per_row(broadcast_depth, &[row[1]], &mut |_| value_row.clone())
    })
}

/// Keeps the elements of each list on axis `depth` whose predicate is true; an
/// element may itself be a list, when the input has more axes than the
/// predicate. An element that is an error value is kept or dropped like any
/// other; a predicate that is an error value makes the list there that error,
/// since it is unknown which elements to keep.
fn filter(value: &Value, predicate: &Value, depth: usize) -> Value {
    apply_per_present_row(depth, &[value, predicate], &mut |row| {
        let (elements, keeps) = (list_of(row[0]), list_of(row[1]));
        if let Some(error) = error_among(keeps) {
            return Value::Error(error.clone());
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
                Value::Scalar(Scalar::Bool(keep)) => *keep,
                other => panic!("a filter predicate holds {other:?}"),
            })
            .map(|(element, _)| element.clone());
        Value::List(kept.collect())
    })
}

/// Concatenates `depth` nested list levels into one row-major list. Empty and
/// null nested lists contribute no elements; a nested list that is an error
/// value makes the whole result that error.
fn concatenate_axes(value: &Value, depth: usize) -> Value {
    assert!(depth >= 1, "concatenating no axes");
    if let Value::Error(_) = value {
        return value.clone();
    }
    // One level is one list already, which is shared.
    if depth == 1 {
        list_of(value);
        return value.clone();
    }
    let mut elements = Vec::new();
    match append_axes(value, depth, &mut elements) {
        Ok(()) => Value::List(elements.into()),
        Err(error) => error,
    }
}

/// Appends to `elements` those `depth` list levels into the list `value`, or
/// gives the first nested list that is an error value.
fn append_axes(value: &Value, depth: usize, elements: &mut Vec<Value>) -> Result<(), Value> {
    if depth == 1 {
        elements.extend_from_slice(list_of(value));
        return Ok(());
    }
    for item in list_of(value) {
        match item {
            Value::Null => {}
            Value::Error(_) => return Err(item.clone()),
            item => append_axes(item, depth - 1, elements)?,
        }
    }
    Ok(())
}

/// Once per row of the first `context_depth` axes, the remaining
/// `input_depth - context_depth` axes of `value` concatenated into one list.
fn flatten(value: &Value, context_depth: usize, input_depth: usize) -> Value {
    apply_per_present_row(context_depth, &[value], &mut |row| {
        concatenate_axes(row[0], input_depth - context_depth)
    })
}

/// Each element converted, at every level of the operand's lists; a conversion
/// takes only present values, so nulls and error values pass through.
fn cast(value: &Value, conversion: &Conversion, depth: usize) -> Value {
    apply_per_present_row(depth, &[value], &mut |row| match row[0] {
        Value::Scalar(scalar) => attempt((conversion.apply)(scalar).map(Value::Scalar)),
        other => panic!("cast of {other:?}"),
    })
}

/// `value ?? fallback`: the fallback, and its error, matter only where the
/// value is null; an error value on the left gives that error.
fn coalesce(value: &Value, fallback: &Value) -> Value {
    match value {
        Value::Null => fallback.clone(),
        value => value.clone(),
    }
}

/// Whether `value` is present; an error value gives that error.
fn has_value(value: &Value) -> Value {
    match value {
        Value::Error(_) => value.clone(),
        value => Value::Scalar(Scalar::Bool(!matches!(value, Value::Null))),
    }
}

fn assert_present(value: &Value) -> Value {
    match value {
        Value::Null => error_value("'!' found null"),
        value => value.clone(),
    }
}
