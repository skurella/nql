import pytest

from nql.errors import AnnotationError
from nql.functions.declarations import Function
from nql.functions.default_catalog import FUNCTION_CATALOG
from nql.planner import ast
from nql.planner.arguments import call_parameters
from nql.span import Span

CALL_SPAN = Span(0, 40)


def _named(*names: str) -> tuple[ast.NamedArgument, ...]:
    """Named arguments, each at its own span: the `i`th at `[10 * i + 1:10 * i + 5]`."""
    return tuple(
        ast.NamedArgument(
            span=Span(10 * i + 1, 10 * i + 5),
            name=name,
            expr=ast.NameRef(span=Span(10 * i + 3, 10 * i + 5), name="x"),
        )
        for i, name in enumerate(names)
    )


def _function(name: str) -> Function:
    function = FUNCTION_CATALOG.function(name)
    assert function is not None
    return function


def _parameter_names(name: str, positional: int, *names: str) -> tuple[str, ...]:
    parameters = call_parameters(_function(name), positional, _named(*names), CALL_SPAN)
    return tuple(parameter.name for parameter in parameters.parameters)


def _error(name: str, positional: int, *names: str) -> tuple[str, Span]:
    with pytest.raises(AnnotationError) as error:
        call_parameters(_function(name), positional, _named(*names), CALL_SPAN)
    return str(error.value), error.value.span


def test_a_call_binds_the_parameters_with_as_many_passed_by_position_as_it_gives() -> None:
    assert _parameter_names("-", 1) == ("operand",)
    assert _parameter_names("-", 2) == ("left", "right")
    assert _parameter_names("+", 2) == ("left", "right")


def test_a_list_function_binds_its_parameters_whatever_named_arguments_are_given() -> None:
    assert _parameter_names("group", 1) == ("input", "by", "into")
    assert _parameter_names("group", 1, "into") == ("input", "by", "into")
    assert _parameter_names("group", 1, "into", "by") == ("input", "by", "into")


def test_a_call_naming_a_parameter_the_function_lacks_is_an_error() -> None:
    assert _error("group", 1, "nope") == ("function 'group' has no parameter 'nope'", Span(1, 5))


def test_a_call_naming_a_parameter_passed_by_position_says_so() -> None:
    assert _error("group", 1, "input") == (
        "parameter 'input' of function 'group' is passed by position",
        Span(1, 5),
    )
    assert _error("-", 1, "right") == (
        "parameter 'right' of function '-' is passed by position",
        Span(1, 5),
    )


def test_a_call_giving_a_number_of_arguments_the_function_lacks_is_an_error() -> None:
    assert _error("group", 2) == ("function 'group' takes 1 positional argument, got 2", CALL_SPAN)
    assert _error("-", 3) == ("function '-' takes 1 or 2 arguments, got 3", CALL_SPAN)


def test_an_unknown_name_is_reported_before_the_argument_count() -> None:
    assert _error("group", 2, "nope") == ("function 'group' has no parameter 'nope'", Span(1, 5))


def test_a_duplicate_named_argument_is_reported_first() -> None:
    assert _error("group", 2, "by", "by") == ("duplicate argument 'by'", Span(11, 15))
