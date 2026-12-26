//! Which parameters a call binds, by how it is written (`planner/arguments.py`).

use std::collections::{BTreeSet, HashSet};

use crate::error::{ErrorKind, NqlError};
use crate::plan::functions::{positional_parameter_count, Function, Parameter, PassedBy};
use crate::syntax::ast;
use crate::syntax::pychar::py_repr_str;
use crate::syntax::span::Span;

fn annotation_error(message: String, span: Span) -> NqlError {
    NqlError::new(ErrorKind::Annotation, message, span)
}

/// The parameters of `function` that a call binds, one list of its
/// `signatures_parameters`. The call is at `span` and gives `positional_count`
/// arguments by position and the `named` ones by name. The call is an error,
/// checked in this order, if it names an argument twice, if it names a
/// parameter the function does not take by name, or if no list has
/// `positional_count` parameters passed by position.
pub fn call_parameters(
    function: &dyn Function,
    positional_count: usize,
    named: &[ast::NamedArgument],
    span: Span,
) -> Result<Vec<Parameter>, NqlError> {
    // Check for duplicate named arguments.
    let mut seen: HashSet<&str> = HashSet::new();
    for named_argument in named {
        if !seen.insert(&named_argument.name) {
            return Err(annotation_error(
                format!("duplicate argument {}", py_repr_str(&named_argument.name)),
                named_argument.span,
            ));
        }
    }

    // Check that each named argument names a parameter passed by name; one
    // passed by position says so.
    let lists = function.signatures_parameters();
    let names_of = |passed_by: PassedBy| -> HashSet<&str> {
        lists
            .iter()
            .flat_map(|list| list.iter())
            .filter(|p| p.passed_by == passed_by)
            .map(|p| p.name)
            .collect()
    };
    let named_names = names_of(PassedBy::Name);
    let positional_names = names_of(PassedBy::Position);
    for named_argument in named {
        let name = named_argument.name.as_str();
        if positional_names.contains(name) {
            return Err(annotation_error(
                format!(
                    "parameter {} of function {} is passed by position",
                    py_repr_str(name),
                    py_repr_str(function.name())
                ),
                named_argument.span,
            ));
        }
        if !named_names.contains(name) {
            return Err(annotation_error(
                format!(
                    "function {} has no parameter {}",
                    py_repr_str(function.name()),
                    py_repr_str(name)
                ),
                named_argument.span,
            ));
        }
    }

    // Take a list for the number of arguments given by position.
    if let Some(list) = lists
        .iter()
        .find(|list| positional_parameter_count(list) == positional_count)
    {
        return Ok(list.to_vec());
    }

    // The text says "positional" only where the function also takes named
    // arguments.
    let counts: BTreeSet<usize> = lists
        .iter()
        .map(|list| positional_parameter_count(list))
        .collect();
    let kind = if named_names.is_empty() {
        "argument"
    } else {
        "positional argument"
    };
    let plural = if counts.iter().eq([1].iter()) {
        ""
    } else {
        "s"
    };
    // A run of many counts, as `concat`'s, is written by its ends.
    let lowest = *counts.first().expect("a function has parameters");
    let highest = *counts.last().expect("a function has parameters");
    let takes = if counts.len() > 3 && highest - lowest + 1 == counts.len() {
        format!("{lowest} to {highest}")
    } else {
        let counts: Vec<String> = counts.iter().map(usize::to_string).collect();
        counts.join(" or ")
    };
    Err(annotation_error(
        format!(
            "function {} takes {takes} {kind}{plural}, got {positional_count}",
            py_repr_str(function.name()),
        ),
        span,
    ))
}
