"""Binding a call's arguments to the parameters of the function it calls
(`nql/planner/arguments.py`), through the variadic functions of
`tests/functions/variadic.py`."""

import pytest

from nql.errors import AnnotationError
from nql.functions.declarations import Function
from nql.functions.signatures import PassedBy
from nql.planner import ast
from nql.planner.arguments import BoundArgument, bind_arguments
from nql.planner.parser import Parser
from tests.functions.variadic import VARIADIC_FUNCTIONS


def _bind(source: str, parser: Parser) -> tuple[BoundArgument, ...]:
    """The binding of the call `source`, which calls a variadic function."""
    call = parser.parse(source)
    assert isinstance(call, ast.Call)
    function = VARIADIC_FUNCTIONS.function(call.name)
    assert isinstance(function, Function)
    return bind_arguments(function, tuple(call.args), tuple(call.named_args), call.span)


def _bound_names(bound: tuple[BoundArgument, ...]) -> list[tuple[str, PassedBy]]:
    return [(argument.parameter.name, argument.parameter.passed_by) for argument in bound]


def test_a_variadic_parameter_binds_each_named_argument_in_written_order(parser: Parser) -> None:
    bound = _bind("describe(b: 1, a: 2, c: 3)", parser)
    assert _bound_names(bound) == [
        ("b", PassedBy.NAME),
        ("a", PassedBy.NAME),
        ("c", PassedBy.NAME),
    ]
    assert all(argument.given for argument in bound)
    assert all(not argument.parameter.variadic for argument in bound)


def test_a_variadic_parameter_gives_its_type_to_each_argument(parser: Parser) -> None:
    function = VARIADIC_FUNCTIONS.function("describe")
    assert function is not None
    (variadic,) = function.parameter_lists()[0]
    bound = _bind("describe(b: 1, a: 2)", parser)
    assert [argument.parameter.type for argument in bound] == [variadic.type, variadic.type]


def test_a_variadic_parameter_binds_no_argument_when_none_is_named(parser: Parser) -> None:
    assert _bind("describe()", parser) == ()


def test_a_variadic_parameter_binds_after_the_positional_arguments(parser: Parser) -> None:
    bound = _bind("describe_after(5, z: 1, y: 2)", parser)
    assert _bound_names(bound) == [
        ("head", PassedBy.POSITION),
        ("z", PassedBy.NAME),
        ("y", PassedBy.NAME),
    ]
    assert _bound_names(_bind("describe_after(5)", parser)) == [("head", PassedBy.POSITION)]


def test_a_variadic_parameter_is_not_matched_by_its_declared_name(parser: Parser) -> None:
    """The declared name `fields` is no name a call must use or may not: a
    call may name an argument `fields`."""
    assert _bound_names(_bind("describe(fields: 1)", parser)) == [("fields", PassedBy.NAME)]


@pytest.mark.parametrize(
    ("source", "message"),
    [
        ("describe(a: 1, b: 2, a: 3)", "duplicate argument 'a'"),
        ("describe(1)", "function 'describe' takes 0 positional arguments, got 1"),
        ("describe(1, a: 2)", "function 'describe' takes 0 positional arguments, got 1"),
        ("describe_after()", "function 'describe_after' takes 1 positional argument, got 0"),
        ("describe_after(a: 1)", "function 'describe_after' takes 1 positional argument, got 0"),
        ("describe_after(1, 2)", "function 'describe_after' takes 1 positional argument, got 2"),
        ("describe_after(1, head: 2)", "parameter 'head' of function 'describe_after' is passed"),
        # `mix` has a signature of one parameter and one with a variadic parameter.
        ("mix(1, a: 2)", "function 'mix' has no parameter 'a'"),
    ],
)
def test_a_call_of_a_variadic_function_checks_its_arguments(
    parser: Parser, source: str, message: str
) -> None:
    with pytest.raises(AnnotationError, match=message):
        _bind(source, parser)


def test_a_named_argument_is_taken_by_the_variadic_signature_the_positional_count_picks(
    parser: Parser,
) -> None:
    """`mix` takes `(head)` or `(head, tail, **fields)`: `a` is taken only by
    a call that gives two arguments by position."""
    assert _bound_names(_bind("mix(1, 2, a: 3)", parser)) == [
        ("head", PassedBy.POSITION),
        ("tail", PassedBy.POSITION),
        ("a", PassedBy.NAME),
    ]


def test_a_function_without_a_variadic_parameter_has_no_parameter_it_does_not_declare(
    parser: Parser,
) -> None:
    call = parser.parse("count(x: 1)")
    assert isinstance(call, ast.Call)
    function = VARIADIC_FUNCTIONS.function("count")
    assert function is not None
    with pytest.raises(AnnotationError, match="function 'count' has no parameter 'x'"):
        bind_arguments(function, tuple(call.args), tuple(call.named_args), call.span)
