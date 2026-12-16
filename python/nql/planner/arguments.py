"""Binding a call's arguments to the parameters of the function it calls."""

from dataclasses import dataclass

from nql.errors import AnnotationError
from nql.functions.declarations import Function
from nql.functions.signatures import Default, Parameter, PassedBy
from nql.planner import ast
from nql.span import Span


@dataclass(frozen=True)
class BoundArguments:
    """What a call gives each parameter of the function it calls: the
    `parameters` its arguments are bound to, in order, and for each, by name,
    its argument. A parameter in `given` has the argument the call writes;
    the argument of any other is the default, synthesized at the call's
    span."""

    parameters: tuple[Parameter[object], ...]
    expressions: dict[str, ast.Expression]
    given: frozenset[str]


def bind_arguments(
    function: Function,
    positional: tuple[ast.Expression, ...],
    named: tuple[ast.NamedArgument, ...],
    span: Span,
) -> BoundArguments:
    """The call's argument for each parameter of the function's parameter
    list that takes as many positional arguments as the call gives:
    positional arguments in order, named ones by name, and a synthesized
    argument for a named parameter the call leaves out. A parameter passed
    by position cannot be given by name. Checks, in this order, for a
    duplicate named argument, a named argument the function does not have,
    and the number of positional arguments. `span` is the call's."""
    _check_unique_named_arguments(named)
    parameter_lists = function.parameter_lists()

    # Check that each named argument names a named parameter.
    named_parameter_names = {
        parameter.name
        for parameters in parameter_lists
        for parameter in parameters
        if parameter.passed_by is PassedBy.NAME
    }
    for named_argument in named:
        if named_argument.name not in named_parameter_names:
            raise AnnotationError(
                f"function {function.name!r} has no parameter {named_argument.name!r}",
                named_argument.span,
            )

    # Check the number of positional arguments against those of the
    # parameter lists; the text says "positional" only where the function
    # also takes named arguments.
    counts = sorted({_positional_count(parameters) for parameters in parameter_lists})
    if len(positional) not in counts:
        kind = "positional argument" if named_parameter_names else "argument"
        plural = "" if counts == [1] else "s"
        raise AnnotationError(
            f"function {function.name!r} takes {' or '.join(map(str, counts))}"
            f" {kind}{plural}, got {len(positional)}",
            span,
        )
    parameters = next(
        parameters
        for parameters in parameter_lists
        if _positional_count(parameters) == len(positional)
    )

    # Bind the positional arguments in order and the named ones by name,
    # synthesizing the default of a named parameter the call leaves out.
    positional_parameters = [
        parameter for parameter in parameters if parameter.passed_by is PassedBy.POSITION
    ]
    named_parameters = [
        parameter for parameter in parameters if parameter.passed_by is PassedBy.NAME
    ]
    expressions = {
        parameter.name: argument
        for parameter, argument in zip(positional_parameters, positional, strict=True)
    }
    given_by_name = {named_argument.name: named_argument.expr for named_argument in named}
    for parameter in named_parameters:
        if parameter.name in given_by_name:
            expressions[parameter.name] = given_by_name[parameter.name]
        else:
            if parameter.default is None:
                raise AnnotationError(
                    f"function {function.name!r} needs argument {parameter.name!r}", span
                )
            expressions[parameter.name] = _default_argument(parameter.default, span)
    return BoundArguments(
        parameters=parameters,
        expressions=expressions,
        given=frozenset({*(parameter.name for parameter in positional_parameters), *given_by_name}),
    )


def _positional_count(parameters: tuple[Parameter[object], ...]) -> int:
    """The number of arguments a call gives by position."""
    return sum(parameter.passed_by is PassedBy.POSITION for parameter in parameters)


def _check_unique_named_arguments(named: tuple[ast.NamedArgument, ...]) -> None:
    """No named argument is given twice."""
    seen: set[str] = set()
    for named_argument in named:
        if named_argument.name in seen:
            raise AnnotationError(
                f"duplicate argument {named_argument.name!r}", named_argument.span
            )
        seen.add(named_argument.name)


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
