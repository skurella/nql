"""Binding a call's arguments to the parameters of the function it calls."""

from dataclasses import dataclass

from nql.errors import AnnotationError
from nql.functions.declarations import Function
from nql.functions.signatures import Default, Parameter, PassedBy, positional_count
from nql.planner import ast
from nql.span import Span


@dataclass(frozen=True)
class BoundArgument:
    """What a call gives one parameter of the function it calls: its
    `expression`, written by the call when `given`, and otherwise the
    parameter's default, synthesized at the call's span."""

    parameter: Parameter[object]
    expression: ast.Expression
    given: bool


def bind_arguments(
    function: Function,
    positional: tuple[ast.Expression, ...],
    named: tuple[ast.NamedArgument, ...],
    span: Span,
) -> tuple[BoundArgument, ...]:
    """The call's argument for each parameter of the function's parameter
    list that takes as many positional arguments as the call gives:
    positional arguments in order, named ones by name, and a synthesized
    argument for a named parameter the call leaves out. A variadic
    parameter is expanded into one parameter per named argument no other
    parameter takes, in written order, each named as the call names it. A
    parameter passed by position cannot be given by name. Checks, in this
    order, for a duplicate named argument, a named argument no parameter
    list of the function has, the number of positional arguments, and a
    named argument the chosen parameter list neither declares nor takes
    through a variadic parameter. The arguments are in the order of the
    parameters. `span` is the call's."""
    _check_unique_named_arguments(named)
    parameter_lists = function.parameter_lists()

    # Check that each named argument names a parameter passed by name.
    named_parameter_names = {
        parameter.name
        for parameters in parameter_lists
        for parameter in parameters
        if parameter.passed_by is PassedBy.NAME
    }
    takes_any_name = any(
        parameter.variadic for parameters in parameter_lists for parameter in parameters
    )
    positional_parameter_names = {
        parameter.name
        for parameters in parameter_lists
        for parameter in parameters
        if parameter.passed_by is PassedBy.POSITION
    }
    for named_argument in named:
        if named_argument.name in positional_parameter_names:
            raise AnnotationError(
                f"parameter {named_argument.name!r} of function {function.name!r}"
                " is passed by position",
                named_argument.span,
            )
        if named_argument.name not in named_parameter_names and not takes_any_name:
            raise AnnotationError(
                f"function {function.name!r} has no parameter {named_argument.name!r}",
                named_argument.span,
            )

    # Check the number of positional arguments against those of the
    # parameter lists; the text says "positional" only where the function
    # also takes named arguments.
    counts = sorted({positional_count(parameters) for parameters in parameter_lists})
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
        if positional_count(parameters) == len(positional)
    )

    # Check that the chosen list takes each named argument, by name or variadically.
    if not any(parameter.variadic for parameter in parameters):
        declared_names = {parameter.name for parameter in parameters}
        for named_argument in named:
            if named_argument.name not in declared_names:
                raise AnnotationError(
                    f"function {function.name!r} has no parameter {named_argument.name!r}",
                    named_argument.span,
                )

    # Bind the positional arguments in order and the named ones by name,
    # synthesizing the default of a named parameter the call leaves out.
    positional_arguments = iter(positional)
    given_by_name = {named_argument.name: named_argument.expr for named_argument in named}
    taken_by_name = {parameter.name for parameter in parameters if not parameter.variadic}
    bound: list[BoundArgument] = []
    for parameter in parameters:
        if parameter.variadic:
            # One parameter per named argument no other parameter takes.
            for named_argument in named:
                if named_argument.name not in taken_by_name:
                    taken = Parameter(
                        named_argument.name,
                        parameter.type,
                        PassedBy.NAME,
                        None,
                        None,
                        variadic=False,
                    )
                    bound.append(BoundArgument(taken, named_argument.expr, given=True))
        elif parameter.passed_by is PassedBy.POSITION:
            bound.append(BoundArgument(parameter, next(positional_arguments), given=True))
        elif parameter.name in given_by_name:
            bound.append(BoundArgument(parameter, given_by_name[parameter.name], given=True))
        else:
            if parameter.default is None:
                raise AnnotationError(
                    f"function {function.name!r} needs argument {parameter.name!r}", span
                )
            default = _default_argument(parameter.default, span)
            bound.append(BoundArgument(parameter, default, given=False))
    return tuple(bound)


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
