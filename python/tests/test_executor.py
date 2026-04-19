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
