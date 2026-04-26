import pytest

from nql.errors import ParseError
from nql.planner.ast import FieldLiteral, Literal, StructLiteral
from nql.planner.parser import Parser

# --- Integer literals --------------------------------------------------------


def test_parse_integer(parser: Parser) -> None:
    node = parser.parse("42")
    assert isinstance(node, Literal)
    assert node.value == 42


def test_integer_span(parser: Parser) -> None:
    node = parser.parse("42")
    assert isinstance(node, Literal)
    assert node.span.start == 0
    assert node.span.end == 2


def test_integer_span_with_leading_whitespace(parser: Parser) -> None:
    node = parser.parse("  42")
    assert isinstance(node, Literal)
    assert node.span.start == 2


# --- Float literals ----------------------------------------------------------


def test_parse_float(parser: Parser) -> None:
    node = parser.parse("3.14")
    assert isinstance(node, Literal)
    assert node.value == 3.14


def test_float_is_not_int(parser: Parser) -> None:
    node = parser.parse("3.14")
    assert isinstance(node, Literal)
    assert isinstance(node.value, float)


# --- Text literals -----------------------------------------------------------


def test_parse_text(parser: Parser) -> None:
    node = parser.parse('"hello"')
    assert isinstance(node, Literal)
    assert node.value == "hello"


def test_text_with_escape(parser: Parser) -> None:
    node = parser.parse(r'"say \"hi\""')
    assert isinstance(node, Literal)
    assert node.value == 'say "hi"'


# --- Bool literals -----------------------------------------------------------


def test_parse_true(parser: Parser) -> None:
    node = parser.parse("true")
    assert isinstance(node, Literal)
    assert node.value is True


def test_parse_false(parser: Parser) -> None:
    node = parser.parse("false")
    assert isinstance(node, Literal)
    assert node.value is False


def test_bool_value_is_bool_not_int(parser: Parser) -> None:
    node = parser.parse("true")
    assert isinstance(node, Literal)
    assert type(node.value) is bool


# --- Struct literals ---------------------------------------------------------


def test_empty_struct(parser: Parser) -> None:
    node = parser.parse("{}")
    assert isinstance(node, StructLiteral)
    assert node.fields == []


def test_single_field_struct(parser: Parser) -> None:
    node = parser.parse('{name: "Alice"}')
    assert isinstance(node, StructLiteral)
    assert len(node.fields) == 1
    assert isinstance(node.fields[0], FieldLiteral)
    assert node.fields[0].name == "name"
    assert isinstance(node.fields[0].value, Literal)
    assert node.fields[0].value.value == "Alice"


def test_multi_field_struct(parser: Parser) -> None:
    node = parser.parse('{name: "Alice", age: 42}')
    assert isinstance(node, StructLiteral)
    assert len(node.fields) == 2
    assert node.fields[0].name == "name"
    assert node.fields[1].name == "age"


def test_trailing_comma_struct(parser: Parser) -> None:
    node = parser.parse('{name: "Alice", age: 42,}')
    assert isinstance(node, StructLiteral)
    assert len(node.fields) == 2


def test_nested_struct(parser: Parser) -> None:
    node = parser.parse("{outer: {inner: 1}}")
    assert isinstance(node, StructLiteral)
    assert isinstance(node.fields[0].value, StructLiteral)


def test_struct_span_covers_braces(parser: Parser) -> None:
    source = "{x: 1}"
    node = parser.parse(source)
    assert isinstance(node, StructLiteral)
    assert node.span.start == 0
    assert node.span.end == len(source)


# --- Field access ------------------------------------------------------------


def test_field_access_simple(parser: Parser) -> None:
    from nql.planner.ast import FieldAccess, StructLiteral

    node = parser.parse("{x: 1}.x")
    assert isinstance(node, FieldAccess)
    assert node.name == "x"
    assert isinstance(node.obj, StructLiteral)


def test_field_access_chained(parser: Parser) -> None:
    from nql.planner.ast import FieldAccess

    node = parser.parse("{a: {b: 2}}.a.b")
    assert isinstance(node, FieldAccess)
    assert node.name == "b"
    assert isinstance(node.obj, FieldAccess)
    assert node.obj.name == "a"


def test_field_access_span(parser: Parser) -> None:
    from nql.planner.ast import FieldAccess

    source = "{x: 1}.x"
    node = parser.parse(source)
    assert isinstance(node, FieldAccess)
    assert node.span.start == 0
    assert node.span.end == len(source)


# --- Arithmetic expressions --------------------------------------------------


def test_parse_binary_add(parser: Parser) -> None:
    from nql.planner.ast import BinaryExpr

    node = parser.parse("1 + 2")
    assert isinstance(node, BinaryExpr)
    assert node.op == "+"


def test_parse_precedence_mul_over_add(parser: Parser) -> None:
    from nql.planner.ast import BinaryExpr

    node = parser.parse("1 + 2 * 3")
    assert isinstance(node, BinaryExpr)
    assert node.op == "+"
    assert isinstance(node.right, BinaryExpr)
    assert node.right.op == "*"


def test_parse_parens_override_precedence(parser: Parser) -> None:
    from nql.planner.ast import BinaryExpr

    node = parser.parse("(1 + 2) * 3")
    assert isinstance(node, BinaryExpr)
    assert node.op == "*"
    assert isinstance(node.left, BinaryExpr)
    assert node.left.op == "+"


def test_parse_unary_neg(parser: Parser) -> None:
    from nql.planner.ast import UnaryExpr

    node = parser.parse("-5")
    assert isinstance(node, UnaryExpr)
    assert node.op == "-"


def test_parse_unary_neg_of_expr(parser: Parser) -> None:
    from nql.planner.ast import BinaryExpr, UnaryExpr

    node = parser.parse("-(1 + 2)")
    assert isinstance(node, UnaryExpr)
    assert isinstance(node.operand, BinaryExpr)


# --- Errors ------------------------------------------------------------------


@pytest.mark.parametrize("query", ["", "   "])
def test_empty_input_raises(parser: Parser, query: str) -> None:
    with pytest.raises(ParseError):
        parser.parse(query)


@pytest.mark.parametrize("query", ["1 2", "@"])
def test_invalid_input_raises(parser: Parser, query: str) -> None:
    with pytest.raises(ParseError):
        parser.parse(query)


# --- Field ref / projection --------------------------------------------------


def test_bare_ident_parses_as_field_ref(parser: Parser) -> None:
    from nql.planner.ast import FieldRef

    node = parser.parse("ident")
    assert isinstance(node, FieldRef)
    assert node.name == "ident"


def test_projection_bare_field(parser: Parser) -> None:
    from nql.planner.ast import BareField, Projection

    node = parser.parse("{x: 1}{x}")
    assert isinstance(node, Projection)
    assert len(node.items) == 1
    assert isinstance(node.items[0], BareField)
    assert node.items[0].name == "x"


def test_projection_computed_field(parser: Parser) -> None:
    from nql.planner.ast import BinaryExpr, ComputedField, FieldRef, Projection

    node = parser.parse("{x: 1}{y: x + 1}")
    assert isinstance(node, Projection)
    assert isinstance(node.items[0], ComputedField)
    assert node.items[0].name == "y"
    assert isinstance(node.items[0].expr, BinaryExpr)
    assert isinstance(node.items[0].expr.left, FieldRef)


def test_projection_star(parser: Parser) -> None:
    from nql.planner.ast import Projection, Star

    node = parser.parse("{x: 1}{*}")
    assert isinstance(node, Projection)
    assert isinstance(node.items[0], Star)
