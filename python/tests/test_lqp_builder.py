import pytest

from nql.exec.ops import BinaryOp
from nql.planner import lqp
from nql.planner.annotator import Annotator
from nql.planner.lqp_builder import Builder
from nql.planner.parser import Parser
from nql.types import BoolType, FieldDef, FloatType, IntType, StructType, TextType


def _build(parser: Parser, source: str) -> lqp.LQPNode:
    node = parser.parse(source)
    annotator = Annotator()
    annotator.visit(node, [])
    return Builder(annotator).build(node)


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
    node = _build(parser, source)
    assert isinstance(node, lqp.LiteralNode)
    assert node.value == expected_value
    assert node.output_type == expected_type


def test_struct_builds_struct_node(parser: Parser) -> None:
    node = _build(parser, '{name: "Alice", age: 42}')
    assert isinstance(node, lqp.StructNode)
    assert [name for name, _ in node.fields] == ["name", "age"]
    assert all(isinstance(child, lqp.LiteralNode) for _, child in node.fields)


def test_struct_output_type(parser: Parser) -> None:
    node = _build(parser, "{x: 1}")
    assert node.output_type == StructType(fields=(FieldDef("x", IntType()),))


def test_nested_struct_builds_nested_nodes(parser: Parser) -> None:
    node = _build(parser, "{outer: {inner: 1}}")
    assert isinstance(node, lqp.StructNode)
    assert isinstance(node.fields[0][1], lqp.StructNode)


def test_field_access_lowers_to_field_access_node(parser: Parser) -> None:
    # `.x` always lowers to a FieldAccessNode wrapping the producer.
    node = _build(parser, "{x: 1}.x")
    assert isinstance(node, lqp.FieldAccessNode)
    assert node.field_name == "x"
    assert isinstance(node.producer, lqp.StructNode)


def test_projection_lowers_to_projection_node(parser: Parser) -> None:
    node = _build(parser, "{x: 1}{x}")
    assert isinstance(node, lqp.ProjectionNode)


def test_projection_bare_lowers_to_field_access(parser: Parser) -> None:
    node = _build(parser, "{x: 1}{x}")
    assert isinstance(node, lqp.ProjectionNode)
    name, child = node.fields[0]
    assert name == "x"
    assert isinstance(child, lqp.FieldAccessNode)
    assert child.field_name == "x"
    assert isinstance(child.producer, lqp.StructNode)


def test_projection_star_lowers_to_field_accesses(parser: Parser) -> None:
    node = _build(parser, "{x: 1, y: 2}{*}")
    assert isinstance(node, lqp.ProjectionNode)
    assert [name for name, _ in node.fields] == ["x", "y"]
    for name, child in node.fields:
        assert isinstance(child, lqp.FieldAccessNode)
        assert child.field_name == name


def test_struct_sibling_ref_shares_producer(parser: Parser) -> None:
    # Sibling ref inside a struct body resolves directly to the bound
    # node — no FieldAccess wrapper.
    node = _build(parser, "{a: 1, b: a}")
    assert isinstance(node, lqp.StructNode)
    a_value = node.fields[0][1]
    b_value = node.fields[1][1]
    assert b_value is a_value
    assert isinstance(b_value, lqp.LiteralNode)


def test_projection_field_access_shared_within_projection(parser: Parser) -> None:
    # `b` (BareField) and `b` inside `c: b + 2` should share one
    # FieldAccessNode for the input's `a` field.
    node = _build(parser, "{a: 1}{b: a, c: b + 2}")
    assert isinstance(node, lqp.ProjectionNode)
    b_node = node.fields[0][1]
    c_node = node.fields[1][1]
    assert isinstance(b_node, lqp.FieldAccessNode)
    assert isinstance(c_node, lqp.BinaryExprNode)
    assert c_node.left is b_node


def test_bare_field_and_computed_field_self_ref_lower_identically(parser: Parser) -> None:
    # `{x:1}{x}` (BareField) and `{x:1}{x: x}` (ComputedField wrapping a
    # FieldRef that resolves through input_frame) take different annotator
    # paths but converge on the same `_field_access(input, "x")` call, so
    # they produce structurally-equivalent LQPs. Different Builder instances
    # give distinct node identities, so we compare reprs.
    bare = _build(parser, "{x: 1}{x}")
    computed = _build(parser, "{x: 1}{x: x}")
    assert repr(bare) == repr(computed)


def test_projection_input_is_built_once(parser: Parser) -> None:
    # Multiple FieldAccessNodes against the same input share the input
    # producer node.
    node = _build(parser, "{a: 1, b: 2}{a, b}")
    assert isinstance(node, lqp.ProjectionNode)
    a_access = node.fields[0][1]
    b_access = node.fields[1][1]
    assert isinstance(a_access, lqp.FieldAccessNode)
    assert isinstance(b_access, lqp.FieldAccessNode)
    assert a_access.producer is b_access.producer


def test_binary_expr_builds_binary_expr_node(parser: Parser) -> None:
    node = _build(parser, "1 + 2")
    assert isinstance(node, lqp.BinaryExprNode)
    assert isinstance(node.op, BinaryOp)
    assert node.op.symbol == "+"
    assert node.output_type == IntType()
