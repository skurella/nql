//! The default catalogs: the type catalog, the scalar functions (operators
//! among them) and the aggregates, written against the core's catalog
//! interfaces as any catalog would be; and the reader of the corpus catalogs.

pub mod aggregates;
pub mod corpus;
pub mod list_functions;
pub mod scalar_functions;
pub mod types;

#[cfg(test)]
#[rustfmt::skip]
mod tests_data;

use std::collections::HashMap;
use std::sync::Arc;

use crate::plan::functions::{AggregateFunction, Function, FunctionCatalog, ScalarFunction};
use crate::types::value::{Scalar, TypeValue, Value};

use list_functions::{FlattenFunction, GroupFunction, HasValueFunction};

/// The default function catalog: every scalar function, each aggregate wrapped
/// in `AggregateFunction`, and `group`, `flatten` and `has_value`, in one
/// table.
pub fn function_catalog() -> FunctionCatalog {
    let scalar_functions = scalar_functions::scalar_functions()
        .into_iter()
        .map(|op| Arc::new(ScalarFunction::new(op)) as Arc<dyn Function>);
    let aggregate_functions = aggregates::aggregates()
        .into_iter()
        .map(|aggregate| Arc::new(AggregateFunction::new(aggregate)) as Arc<dyn Function>);
    let list_functions: [Arc<dyn Function>; 3] = [
        Arc::new(GroupFunction::new()),
        Arc::new(FlattenFunction::new()),
        Arc::new(HasValueFunction::new()),
    ];
    let functions: HashMap<String, Arc<dyn Function>> = scalar_functions
        .chain(aggregate_functions)
        .chain(list_functions)
        .map(|function| (function.name().to_string(), function))
        .collect();
    FunctionCatalog::new(functions)
}

// --- Reading values ----------------------------------------------------------

// A kernel gets values of its parameter types; anything else means the LQP
// builder failed to cast an operand, so these panic.

fn int_of(value: &Value) -> i64 {
    match value {
        Value::Scalar(Scalar::Int(n)) => *n,
        other => panic!("{other:?} is not a value of int"),
    }
}

fn float_of(value: &Value) -> f64 {
    match value {
        Value::Scalar(Scalar::Float(x)) => *x,
        other => panic!("{other:?} is not a value of float"),
    }
}

fn text_of(value: &Value) -> &str {
    match value {
        Value::Scalar(Scalar::Text(text)) => text,
        other => panic!("{other:?} is not a value of text"),
    }
}

fn bool_of(value: &Value) -> bool {
    match value {
        Value::Scalar(Scalar::Bool(b)) => *b,
        other => panic!("{other:?} is not a value of bool"),
    }
}

fn type_of(value: &Value) -> &TypeValue {
    match value {
        Value::Scalar(Scalar::Type(type_value)) => type_value,
        other => panic!("{other:?} is not a value of type"),
    }
}

/// The `N` operands of a kernel, each read by `read`.
fn operands<'a, T, const N: usize>(values: &[&'a Value], read: fn(&'a Value) -> T) -> [T; N] {
    let values: [&'a Value; N] = values
        .try_into()
        .unwrap_or_else(|_| panic!("{} operands for a kernel of {N}", values.len()));
    values.map(read)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_function_catalog_holds_every_function_in_one_table() {
        let catalog = function_catalog();
        let mut names: Vec<&str> = catalog.functions.keys().map(String::as_str).collect();
        names.sort_unstable();
        let mut expected = vec![
            "+",
            "-",
            "*",
            "/",
            "//",
            "%",
            "=",
            "!=",
            "<",
            "<=",
            ">",
            ">=",
            "and",
            "or",
            "not",
            "?",
            "list",
            "count",
            "single",
            "sum",
            "min",
            "max",
            "avg",
            "any",
            "all",
            "group",
            "flatten",
            "has_value",
        ];
        expected.sort_unstable();

        assert_eq!(names, expected);
        for (name, function) in &catalog.functions {
            assert_eq!(function.name(), name);
        }
    }

    #[test]
    #[should_panic(expected = "is not a value of int")]
    fn a_kernel_asserts_the_type_of_its_operands() {
        let value = Value::Scalar(Scalar::Float(1.0));

        let [_] = operands(&[&value], int_of);
    }
}
