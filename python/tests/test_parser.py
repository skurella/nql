import pytest

from nql.errors import ParseError
from nql.planner.ast import Literal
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


# --- Errors ------------------------------------------------------------------


@pytest.mark.parametrize("query", ["", "   "])
def test_empty_input_raises(parser: Parser, query: str) -> None:
    with pytest.raises(ParseError):
        parser.parse(query)


@pytest.mark.parametrize("query", ["ident", "1 2", "@"])
def test_invalid_input_raises(parser: Parser, query: str) -> None:
    with pytest.raises(ParseError):
        parser.parse(query)
