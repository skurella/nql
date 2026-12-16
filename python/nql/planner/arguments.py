"""Binding a call's arguments to the parameters of the function it calls."""

from nql.errors import AnnotationError
from nql.functions.declarations import Default, ListFunction, ScalarFunction
from nql.planner import ast
from nql.span import Span


def bind_arguments(node: ast.Call, function: ListFunction) -> dict[str, ast.Expression]:
    """The call's argument for each of `function`'s parameters: positional
    arguments in order, named ones by name, and a synthesized argument for
    a named parameter the call leaves out. Checks, in this order, for a
    duplicate named argument, a named argument the function does not
    have, and the number of positional arguments."""
    _check_unique_named_arguments(node)

    # Check that each named argument names a named parameter.
    named_parameter_names = {parameter.name for parameter in function.named_parameters}
    for named_arg in node.named_args:
        if named_arg.name not in named_parameter_names:
            raise AnnotationError(
                f"function {node.name!r} has no parameter {named_arg.name!r}", named_arg.span
            )

    # Check the number of positional arguments; the text says "positional"
    # only where the function also takes named arguments.
    if len(node.args) != len(function.positional_parameters):
        kind = "positional argument" if function.named_parameters else "argument"
        plural = "" if len(function.positional_parameters) == 1 else "s"
        raise AnnotationError(
            f"function {node.name!r} takes {len(function.positional_parameters)}"
            f" {kind}{plural}, got {len(node.args)}",
            node.span,
        )

    # Bind the positional arguments in order and the named ones by name,
    # synthesizing the default of a named parameter the call leaves out.
    arguments = {
        parameter.name: argument
        for parameter, argument in zip(function.positional_parameters, node.args, strict=True)
    }
    given = {named_arg.name: named_arg.expr for named_arg in node.named_args}
    for parameter in function.named_parameters:
        if parameter.name in given:
            arguments[parameter.name] = given[parameter.name]
        else:
            arguments[parameter.name] = _default_argument(parameter.default, node.span)
    return arguments


def bind_scalar_arguments(node: ast.Call, function: ScalarFunction) -> None:
    """Checks a call of a scalar function by name: its arguments are
    positional, as many as one of its `arities`."""
    _check_unique_named_arguments(node)
    if node.named_args:
        named_arg = node.named_args[0]
        raise AnnotationError(
            f"function {node.name!r} has no parameter {named_arg.name!r}", named_arg.span
        )
    counts = sorted(function.arities)
    if len(node.args) not in counts:
        plural = "" if counts == [1] else "s"
        raise AnnotationError(
            f"function {node.name!r} takes {' or '.join(map(str, counts))} argument{plural},"
            f" got {len(node.args)}",
            node.span,
        )


def _check_unique_named_arguments(node: ast.Call) -> None:
    """No named argument is given twice."""
    seen: set[str] = set()
    for named_arg in node.named_args:
        if named_arg.name in seen:
            raise AnnotationError(f"duplicate argument {named_arg.name!r}", named_arg.span)
        seen.add(named_arg.name)


def _default_argument(default: Default, span: Span) -> ast.Expression:
    """The argument a call that leaves out a parameter gets, at the call's span."""
    match default:
        case Default.ALL_FIELDS:
            return ast.Struct(span=span, fields=[ast.Star(span=span)])
        case Default.IT_AS_VALUE:
            # Built for binding only: `group` lowers a left-out `into:` itself,
            # to its group node's `value` field.
            it = ast.NameRef(span=span, name=ast.IT)
            return ast.Struct(span=span, fields=[ast.NamedField(span=span, name="value", expr=it)])
        case Default.ELEMENT:
            # Built for binding only: `sort` lowers a left-out `by:` itself,
            # to the element.
            return ast.NameRef(span=span, name=ast.IT)
