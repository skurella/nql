import pytest

from nql.planner.annotator import annotate
from nql.planner.lqp import LiteralNode, StructNode
from nql.planner.lqp_builder import build
from nql.planner.parser import Parser
from nql.types import BoolType, FieldDef, FloatType, IntType, StructType, TextType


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


def test_struct_builds_struct_node(parser: Parser) -> None:
    node = parser.parse('{name: "Alice", age: 42}')
    annotate(node)
    lqp = build(node)
    assert isinstance(lqp, StructNode)
    assert len(lqp.fields) == 2
    assert lqp.fields[0][0] == "name"
    assert lqp.fields[1][0] == "age"
    assert isinstance(lqp.fields[0][1], LiteralNode)
    assert isinstance(lqp.fields[1][1], LiteralNode)


def test_struct_output_type(parser: Parser) -> None:
    node = parser.parse("{x: 1}")
    annotate(node)
    lqp = build(node)
    assert lqp.output_type == StructType(fields=(FieldDef("x", IntType()),))


def test_nested_struct_builds_nested_nodes(parser: Parser) -> None:
    node = parser.parse("{outer: {inner: 1}}")
    annotate(node)
    lqp = build(node)
    assert isinstance(lqp, StructNode)
    assert isinstance(lqp.fields[0][1], StructNode)


def test_field_access_builds_field_access_node(parser: Parser) -> None:
    from nql.planner.lqp import FieldAccessNode

    node = parser.parse("{x: 1}.x")
    annotate(node)
    lqp = build(node)
    assert isinstance(lqp, FieldAccessNode)
    assert lqp.field == "x"
    assert isinstance(lqp.obj, StructNode)
    assert lqp.output_type == IntType()


def test_binary_expr_builds_binary_expr_node(parser: Parser) -> None:
    from nql.exec.ops import BinaryOp
    from nql.planner.lqp import BinaryExprNode

    node = parser.parse("1 + 2")
    annotate(node)
    result = build(node)
    assert isinstance(result, BinaryExprNode)
    assert isinstance(result.op, BinaryOp)
    assert result.op.symbol == "+"
    assert result.output_type == IntType()
