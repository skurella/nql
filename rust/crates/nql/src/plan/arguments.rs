//! Binding a call's arguments to the parameters of the function it calls
//! (`planner/arguments.py`).

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use crate::error::{ErrorKind, NqlError};
use crate::plan::functions::{Default as ParameterDefault, ListFunction};
use crate::syntax::ast::{self, AstId, Expression, Field};
use crate::syntax::pychar::py_repr_str;
use crate::syntax::span::Span;

fn annotation_error(message: String, span: Span) -> NqlError {
    NqlError::new(ErrorKind::Annotation, message, span)
}

/// The call's argument for each of `function`'s parameters: positional
/// arguments in order, named ones by name, and a synthesized argument for a
/// named parameter the call leaves out. Checks, in this order, for a
/// duplicate named argument, a named argument the function does not have,
/// and the number of positional arguments.
pub fn bind_arguments<'a>(
    node: &'a ast::Call,
    function: &dyn ListFunction,
) -> Result<HashMap<&'static str, Cow<'a, Expression>>, NqlError> {
    // Check for duplicate named arguments.
    let mut seen: HashSet<&str> = HashSet::new();
    for named_arg in &node.named_args {
        if !seen.insert(&named_arg.name) {
            return Err(annotation_error(
                format!("duplicate argument {}", py_repr_str(&named_arg.name)),
                named_arg.span,
            ));
        }
    }

    // Check that each named argument names a named parameter.
    for named_arg in &node.named_args {
        let known = function
            .named_parameters()
            .iter()
            .any(|parameter| parameter.parameter.name == named_arg.name);
        if !known {
            return Err(annotation_error(
                format!(
                    "function {} has no parameter {}",
                    py_repr_str(&node.name),
                    py_repr_str(&named_arg.name)
                ),
                named_arg.span,
            ));
        }
    }

    // Check the number of positional arguments; the text says "positional"
    // only where the function also takes named arguments.
    let positional = function.positional_parameters();
    if node.args.len() != positional.len() {
        let kind = if function.named_parameters().is_empty() {
            "argument"
        } else {
            "positional argument"
        };
        let plural = if positional.len() == 1 { "" } else { "s" };
        return Err(annotation_error(
            format!(
                "function {} takes {} {kind}{plural}, got {}",
                py_repr_str(&node.name),
                positional.len(),
                node.args.len()
            ),
            node.span,
        ));
    }

    // Bind the positional arguments in order and the named ones by name,
    // synthesizing the default of a named parameter the call leaves out.
    let mut arguments: HashMap<&'static str, Cow<'a, Expression>> = HashMap::new();
    for (parameter, argument) in positional.iter().zip(&node.args) {
        arguments.insert(parameter.name, Cow::Borrowed(argument));
    }
    for parameter in function.named_parameters() {
        let given = node
            .named_args
            .iter()
            .find(|named_arg| named_arg.name == parameter.parameter.name);
        let argument = match given {
            Some(named_arg) => Cow::Borrowed(&*named_arg.expr),
            None => Cow::Owned(default_argument(parameter.default, node.span)),
        };
        arguments.insert(parameter.parameter.name, argument);
    }
    Ok(arguments)
}

/// The argument a call that leaves out a parameter gets, at the call's span.
/// Its nodes are synthetic: the builder never records them.
fn default_argument(default: ParameterDefault, span: Span) -> Expression {
    let synthetic = AstId::SYNTHETIC;
    match default {
        ParameterDefault::AllFields => Expression::Struct(ast::Struct::new(
            synthetic,
            span,
            vec![Field::Star(ast::Star::new(synthetic, span))],
            None,
        )),
        // Built for binding only: `group` lowers a left-out `into:` itself,
        // to its group node's `value` field.
        ParameterDefault::ItAsValue => {
            let it = Expression::NameRef(ast::NameRef::new(synthetic, span, ast::IT.to_string()));
            Expression::Struct(ast::Struct::new(
                synthetic,
                span,
                vec![Field::Named(ast::NamedField::new(
                    synthetic,
                    span,
                    "value".to_string(),
                    it,
                ))],
                None,
            ))
        }
    }
}
