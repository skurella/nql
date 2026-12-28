//! Which parameters a call binds, by how it is written
//! (`planner/arguments.py`).

use std::collections::{BTreeSet, HashSet};

use crate::error::{ErrorKind, NqlError};
use crate::plan::functions::{Function, ParameterList, PassedBy, positional_parameter_count};
use crate::syntax::ast::NamedArgument;
use crate::syntax::pychar::py_repr_str;
use crate::syntax::span::Span;

fn annotation_error(message: String, span: Span) -> NqlError {
    NqlError::new(ErrorKind::Annotation, message, span)
}

/// The parameters of `function` that a call binds, one list of
/// `function.signatures_parameters()`. The call is at `span` and gives
/// `positional_count` arguments by position and the `named` ones by name. The
/// lists with that many parameters passed by position name them alike
/// (`check_signatures` asserts it) and differ only in their types, which
/// binding does not read, so the first is the one. The call is an error,
/// checked in this order, if it names an argument twice, if it names a
/// parameter the function does not take by name, or if no list has
/// `positional_count` parameters passed by position.
pub fn call_parameters<'f>(
    function: &'f dyn Function,
    positional_count: usize,
    named: &[NamedArgument],
    span: Span,
) -> Result<&'f ParameterList, NqlError> {
    check_unique_named_arguments(named)?;
    let lists = function.signatures_parameters();

    // Check that each named argument names a parameter passed by name; one
    // passed by position says so.
    let names_passed = |passed_by: PassedBy| -> HashSet<&str> {
        let parameters = lists.iter().flatten();
        parameters
            .filter(|parameter| parameter.passed_by == passed_by)
            .map(|parameter| parameter.name)
            .collect()
    };
    let named_parameter_names = names_passed(PassedBy::Name);
    let positional_parameter_names = names_passed(PassedBy::Position);
    let function_name = py_repr_str(function.name());
    for named_argument in named {
        let name = named_argument.name.as_str();
        if positional_parameter_names.contains(name) {
            let message = format!(
                "parameter {} of function {function_name} is passed by position",
                py_repr_str(name)
            );
            return Err(annotation_error(message, named_argument.span));
        }
        if !named_parameter_names.contains(name) {
            let message = format!(
                "function {function_name} has no parameter {}",
                py_repr_str(name)
            );
            return Err(annotation_error(message, named_argument.span));
        }
    }

    // Take a list for the number of arguments given by position.
    for parameters in lists {
        if positional_parameter_count(parameters) == positional_count {
            return Ok(parameters);
        }
    }

    // The text says "positional" only where the function also takes named
    // arguments.
    let counts: BTreeSet<usize> = lists
        .iter()
        .map(|parameters| positional_parameter_count(parameters))
        .collect();
    let kind = if named_parameter_names.is_empty() {
        "argument"
    } else {
        "positional argument"
    };
    let plural = if counts.iter().eq([1].iter()) {
        ""
    } else {
        "s"
    };
    let counts: Vec<String> = counts.iter().map(usize::to_string).collect();
    let message = format!(
        "function {function_name} takes {} {kind}{plural}, got {positional_count}",
        counts.join(" or ")
    );
    Err(annotation_error(message, span))
}

/// No named argument is given twice.
fn check_unique_named_arguments(named: &[NamedArgument]) -> Result<(), NqlError> {
    let mut seen: HashSet<&str> = HashSet::new();
    for named_argument in named {
        if !seen.insert(&named_argument.name) {
            let message = format!("duplicate argument {}", py_repr_str(&named_argument.name));
            return Err(annotation_error(message, named_argument.span));
        }
    }
    Ok(())
}
