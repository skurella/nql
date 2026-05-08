from collections.abc import Callable

import pytest

from nql.errors import ParseError
from nql.planner.parser import Parser

# --- Integer literals --------------------------------------------------------


def test_parse_integer(ast_matches_snapshot: Callable[[str], bool]) -> None:
    assert ast_matches_snapshot("42")


def test_integer_span(ast_matches_snapshot: Callable[[str], bool]) -> None:
    assert ast_matches_snapshot("42")


def test_integer_span_with_leading_whitespace(ast_matches_snapshot: Callable[[str], bool]) -> None:
    assert ast_matches_snapshot("  42")


# --- Float literals ----------------------------------------------------------


def test_parse_float(ast_matches_snapshot: Callable[[str], bool]) -> None:
    assert ast_matches_snapshot("3.14")


def test_float_is_not_int(ast_matches_snapshot: Callable[[str], bool]) -> None:
    # repr(3.14) == '3.14', repr(3) == '3' — snapshot distinguishes them.
    assert ast_matches_snapshot("3.14")


# --- Text literals -----------------------------------------------------------


def test_parse_text(ast_matches_snapshot: Callable[[str], bool]) -> None:
    assert ast_matches_snapshot('"hello"')


def test_text_with_escape(ast_matches_snapshot: Callable[[str], bool]) -> None:
    assert ast_matches_snapshot(r'"say \"hi\""')


# --- Bool literals -----------------------------------------------------------


def test_parse_true(ast_matches_snapshot: Callable[[str], bool]) -> None:
    assert ast_matches_snapshot("true")


def test_parse_false(ast_matches_snapshot: Callable[[str], bool]) -> None:
    assert ast_matches_snapshot("false")


def test_bool_value_is_bool_not_int(ast_matches_snapshot: Callable[[str], bool]) -> None:
    # repr(True) == 'True', repr(1) == '1' — snapshot distinguishes them.
    assert ast_matches_snapshot("true")


# --- Struct literals ---------------------------------------------------------


def test_empty_struct(ast_matches_snapshot: Callable[[str], bool]) -> None:
    assert ast_matches_snapshot("{}")


def test_single_field_struct(ast_matches_snapshot: Callable[[str], bool]) -> None:
    assert ast_matches_snapshot('{name: "Alice"}')


def test_shorthand_struct_item(ast_matches_snapshot: Callable[[str], bool]) -> None:
    assert ast_matches_snapshot("{name}")


def test_multi_field_struct(ast_matches_snapshot: Callable[[str], bool]) -> None:
    assert ast_matches_snapshot('{name: "Alice", age: 42}')


def test_trailing_comma_struct(ast_matches_snapshot: Callable[[str], bool]) -> None:
    assert ast_matches_snapshot('{name: "Alice", age: 42,}')


def test_nested_struct(ast_matches_snapshot: Callable[[str], bool]) -> None:
    assert ast_matches_snapshot("{outer: {inner: 1}}")


def test_struct_span_covers_braces(ast_matches_snapshot: Callable[[str], bool]) -> None:
    assert ast_matches_snapshot("{x: 1}")


# --- Field access ------------------------------------------------------------


def test_field_access_simple(ast_matches_snapshot: Callable[[str], bool]) -> None:
    assert ast_matches_snapshot("{x: 1}.x")


def test_field_access_chained(ast_matches_snapshot: Callable[[str], bool]) -> None:
    assert ast_matches_snapshot("{a: {b: 2}}.a.b")


def test_field_access_span(ast_matches_snapshot: Callable[[str], bool]) -> None:
    assert ast_matches_snapshot("{x: 1}.x")


# --- Arithmetic expressions --------------------------------------------------


def test_parse_binary_add(ast_matches_snapshot: Callable[[str], bool]) -> None:
    assert ast_matches_snapshot("1 + 2")


def test_parse_precedence_mul_over_add(ast_matches_snapshot: Callable[[str], bool]) -> None:
    assert ast_matches_snapshot("1 + 2 * 3")


def test_parse_parens_override_precedence(ast_matches_snapshot: Callable[[str], bool]) -> None:
    assert ast_matches_snapshot("(1 + 2) * 3")


def test_parse_unary_neg(ast_matches_snapshot: Callable[[str], bool]) -> None:
    assert ast_matches_snapshot("-5")


def test_parse_unary_neg_of_expr(ast_matches_snapshot: Callable[[str], bool]) -> None:
    assert ast_matches_snapshot("-(1 + 2)")


# --- Comparison / boolean expressions ----------------------------------------


@pytest.mark.parametrize("source", ["1 = 2", "1 != 2", "1 < 2", "1 <= 2", "1 > 2", "1 >= 2"])
def test_parse_comparison_operator(
    ast_matches_snapshot: Callable[[str], bool], source: str
) -> None:
    assert ast_matches_snapshot(source)


def test_parse_logical_and(ast_matches_snapshot: Callable[[str], bool]) -> None:
    assert ast_matches_snapshot("true and false")


def test_parse_logical_or(ast_matches_snapshot: Callable[[str], bool]) -> None:
    assert ast_matches_snapshot("true or false")


def test_parse_unary_not(ast_matches_snapshot: Callable[[str], bool]) -> None:
    assert ast_matches_snapshot("not true")


def test_parse_unary_not_of_expr(ast_matches_snapshot: Callable[[str], bool]) -> None:
    assert ast_matches_snapshot("not (1 = 1)")


def test_parse_precedence_and_over_or(ast_matches_snapshot: Callable[[str], bool]) -> None:
    assert ast_matches_snapshot("true or false and false")


def test_parse_precedence_comparison_over_and(
    ast_matches_snapshot: Callable[[str], bool],
) -> None:
    assert ast_matches_snapshot("1 < 2 and 3 > 4")


def test_parse_precedence_arithmetic_over_comparison(
    ast_matches_snapshot: Callable[[str], bool],
) -> None:
    assert ast_matches_snapshot("1 + 2 < 3 * 4")


# --- Filter ------------------------------------------------------------------


@pytest.mark.parametrize(
    "source",
    [
        "students[cohort >= 2024]",
        'students[cohort >= 2024][name = "Ada"]',
        "students[cohort >= 2024].name",
        "students[cohort >= 2024]{name}",
        "courses.lectures[week > 1]",
        "students[true] + 1",
    ],
)
def test_parse_filter(ast_matches_snapshot: Callable[[str], bool], source: str) -> None:
    assert ast_matches_snapshot(source)


# --- Errors ------------------------------------------------------------------


@pytest.mark.parametrize("query", ["", "   "])
def test_empty_input_raises(parser: Parser, query: str) -> None:
    with pytest.raises(ParseError):
        parser.parse(query)


@pytest.mark.parametrize("query", ["1 2", "@"])
def test_invalid_input_raises(parser: Parser, query: str) -> None:
    with pytest.raises(ParseError):
        parser.parse(query)


@pytest.mark.parametrize(
    "query", ["1 < 2 < 3", "1 = 2 = 3", "1 != 2 != 3", "1 <= 2 <= 3", "1 < 2 = 3"]
)
def test_comparison_chaining_is_parse_error(parser: Parser, query: str) -> None:
    with pytest.raises(ParseError):
        parser.parse(query)


# --- Field ref / projection --------------------------------------------------


def test_bare_ident_parses_as_name_ref(ast_matches_snapshot: Callable[[str], bool]) -> None:
    assert ast_matches_snapshot("ident")


def test_projection_bare_field(ast_matches_snapshot: Callable[[str], bool]) -> None:
    assert ast_matches_snapshot("{x: 1}{x}")


def test_projection_computed_field(ast_matches_snapshot: Callable[[str], bool]) -> None:
    assert ast_matches_snapshot("{x: 1}{y: x + 1}")


def test_projection_star(ast_matches_snapshot: Callable[[str], bool]) -> None:
    assert ast_matches_snapshot("{x: 1}{*}")


# --- Group by ----------------------------------------------------------------


@pytest.mark.parametrize(
    "source",
    [
        "staff.group_by(title)",
        "staff.group_by(name, title)",
        "staff.group_by(*)",
        "staff.group_by(title, *)",
        "staff.group_by(title){title, value}",
        "staff.group_by()",
    ],
)
def test_parse_group_by(ast_matches_snapshot: Callable[[str], bool], source: str) -> None:
    assert ast_matches_snapshot(source)


# --- Aggregates --------------------------------------------------------------


@pytest.mark.parametrize(
    "source",
    [
        "count(customers)",
        "sum(customers)",
        "min(customers)",
        "max(customers)",
        "avg(customers)",
        "sum(customers.age)",
        "sum(customers.orders.total)",
        "customers{c: count(orders)}",
        "customers[count(orders) > 5]",
        "sum(sum(customers.orders.total))",
        "sum(orders.total) / count(orders)",
        "-sum(customers.age)",
        "not count(customers) > 0",
    ],
)
def test_parse_aggregate(ast_matches_snapshot: Callable[[str], bool], source: str) -> None:
    assert ast_matches_snapshot(source)


@pytest.mark.parametrize(
    "query",
    [
        "count()",
        "sum()",
        "count",  # bare aggregate name without parens
        "sum(",
        "sum(x,",
    ],
)
def test_aggregate_parse_errors(parser: Parser, query: str) -> None:
    with pytest.raises(ParseError):
        parser.parse(query)
