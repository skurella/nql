"""Which parameters a call binds, by how it is written."""

from nql.errors import AnnotationError
from nql.functions.declarations import Function
from nql.functions.signatures import ParameterList, PassedBy
from nql.planner import ast
from nql.span import Span


def call_parameters(
    function: Function, positional_count: int, named: tuple[ast.NamedArgument, ...], span: Span
) -> ParameterList:
    """The parameters of `function` that a call binds, one entry of
    `function.signatures`. The call is at `span` and gives `positional_count`
    arguments by position and the `named` ones by name. The entries with that
    many parameters passed by position agree on all but their types (`Function`
    asserts it), which binding does not read, so the first is the one. The call
    is an error, checked in this order, if it names an argument twice, if it
    names a parameter the function does not take by name, or if no entry has
    `positional_count` parameters passed by position."""
    _check_unique_named_arguments(named)
    parameters = [parameter for entry in function.signatures for parameter in entry.parameters]

    # Check that each named argument names a parameter passed by name; one passed
    # by position says so.
    named_parameter_names = {p.name for p in parameters if p.passed_by is PassedBy.NAME}
    positional_parameter_names = {p.name for p in parameters if p.passed_by is PassedBy.POSITION}
    for named_argument in named:
        if named_argument.name in positional_parameter_names:
            raise AnnotationError(
                f"parameter {named_argument.name!r} of function {function.name!r}"
                " is passed by position",
                named_argument.span,
            )
        if named_argument.name not in named_parameter_names:
            raise AnnotationError(
                f"function {function.name!r} has no parameter {named_argument.name!r}",
                named_argument.span,
            )

    # Take an entry for the number of arguments given by position.
    for entry in function.signatures:
        if entry.positional_count == positional_count:
            return entry

    # The text says "positional" only where the function also takes named arguments.
    counts = sorted({entry.positional_count for entry in function.signatures})
    kind = "positional argument" if named_parameter_names else "argument"
    plural = "" if counts == [1] else "s"
    raise AnnotationError(
        f"function {function.name!r} takes {' or '.join(map(str, counts))}"
        f" {kind}{plural}, got {positional_count}",
        span,
    )


def _check_unique_named_arguments(named: tuple[ast.NamedArgument, ...]) -> None:
    """No named argument is given twice."""
    seen: set[str] = set()
    for named_argument in named:
        if named_argument.name in seen:
            raise AnnotationError(
                f"duplicate argument {named_argument.name!r}", named_argument.span
            )
        seen.add(named_argument.name)
