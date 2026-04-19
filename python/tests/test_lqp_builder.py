import pytest

from nql.planner.annotator import annotate
from nql.planner.lqp import LiteralNode
from nql.planner.lqp_builder import build
from nql.planner.parser import Parser
from nql.types import BoolType, FloatType, IntType, TextType


@pytest.mark.parametrize(
    "source,expected_value,expected_type",
    [
        ("42", 42, IntType()),
        ("3.14", 3.14, FloatType()),
        ('"hello"', "hello", TextType()),
        ("true", True, BoolType()),
        ("false", False, BoolType()),
    ],
)
def test_literal_node(
    parser: Parser, source: str, expected_value: object, expected_type: object
) -> None:
    node = parser.parse(source)
    annotate(node)
    lqp = build(node)
    assert isinstance(lqp, LiteralNode)
    assert lqp.value == expected_value
    assert lqp.output_type == expected_type
