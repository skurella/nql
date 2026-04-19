import pytest

from nql.exec.executor import execute
from nql.planner.annotator import annotate
from nql.planner.lqp_builder import build
from nql.planner.parser import Parser


def _run(parser: Parser, source: str) -> object:
    node = parser.parse(source)
    annotate(node)
    return execute(build(node))


@pytest.mark.parametrize(
    "source,expected",
    [
        ("42", 42),
        ("0", 0),
        ("3.14", 3.14),
        ("0.5", 0.5),
        ('"hello"', "hello"),
        ("true", True),
        ("false", False),
    ],
)
def test_execute_scalar(parser: Parser, source: str, expected: object) -> None:
    assert _run(parser, source) == expected


def test_execute_bool_is_not_int(parser: Parser) -> None:
    assert type(_run(parser, "true")) is bool


def test_execute_empty_struct(parser: Parser) -> None:
    assert _run(parser, "{}") == {}


def test_execute_struct(parser: Parser) -> None:
    assert _run(parser, '{name: "Alice", age: 42}') == {"name": "Alice", "age": 42}


def test_execute_nested_struct(parser: Parser) -> None:
    assert _run(parser, "{point: {x: 1, y: 2}}") == {"point": {"x": 1, "y": 2}}


def test_execute_field_access(parser: Parser) -> None:
    assert _run(parser, "{x: 1}.x") == 1


def test_execute_field_access_text(parser: Parser) -> None:
    assert _run(parser, '{name: "Alice"}.name') == "Alice"


def test_execute_field_access_chained(parser: Parser) -> None:
    assert _run(parser, "{a: {b: 99}}.a.b") == 99
