from collections.abc import Callable

import pytest

from tests.conftest import ParseErrorChecker

PARSE_ERROR_QUERIES = [
    "",
    "   ",
    "1 2",
    "@",
    "1 < 2 < 3",
    "1 = 2 = 3",
    "1 != 2 != 3",
    "1 <= 2 <= 3",
    "1 < 2 = 3",
    "count()",
    "sum()",
    "sum(",
    "sum(x,",
    # Projection requires a leading dot: `students.{name}`.
    "students{name}",
    "{x: 1}{x}",
    "students[cohort >= 2024]{name}",
    # Only a known function can be called; a field cannot be called, and
    # there are no method calls. The first unknown call in source order is
    # reported.
    "foo(1)",
    "COUNT(students)",
    "group_by(x)",
    "{x: 1}.{y: x(1)}",
    "{x: 1, y: x (1)}",
    "{f: 1}.{y: f\n(1)}",
    "foo(bar(1))",
    "{a: foo(1), b: bar(2)}",
    "baz(1) + count(foo(2))",
    "students.count(name)",
    "{x: 1}.x(1)",
    "count(students)(1)",
    "{count(1)}",
    "students.{count(name)}",
    # The name is only checked once the call parses.
    "foo()",
    # `42.` lexes as a float, so a literal needs parentheses: `(42).{x}`.
    "42.{x}",
]

# --- Literals ----------------------------------------------------------------


@pytest.mark.parametrize(
    "source",
    [
        "42",
        "  42",
        "3.14",
        '"hello"',
        r'"say \"hi\""',
        "true",
        "false",
    ],
)
def test_parse_literals(ast_matches_snapshot: Callable[[str], bool], source: str) -> None:
    assert ast_matches_snapshot(source)


# --- Struct literals ---------------------------------------------------------


@pytest.mark.parametrize(
    "source",
    [
        "{}",
        '{name: "Alice"}',
        "{name}",
        '{name: "Alice", age: 42}',
        '{name: "Alice", age: 42,}',
        "{outer: {inner: 1}}",
        "{x: 1}",
    ],
)
def test_parse_struct_literals(ast_matches_snapshot: Callable[[str], bool], source: str) -> None:
    assert ast_matches_snapshot(source)


# --- Field access ------------------------------------------------------------


@pytest.mark.parametrize(
    "source",
    [
        "{x: 1}.x",
        "{a: {b: 2}}.a.b",
        "{x: 1}.x",
    ],
)
def test_parse_field_access(ast_matches_snapshot: Callable[[str], bool], source: str) -> None:
    assert ast_matches_snapshot(source)


# --- Arithmetic expressions --------------------------------------------------


@pytest.mark.parametrize(
    "source",
    [
        "1 + 2",
        "1 + 2 * 3",
        "(1 + 2) * 3",
        "-5",
        "-(1 + 2)",
    ],
)
def test_parse_arithmetic_expression(
    ast_matches_snapshot: Callable[[str], bool], source: str
) -> None:
    assert ast_matches_snapshot(source)


# --- Comparison / boolean expressions ----------------------------------------


@pytest.mark.parametrize("source", ["1 = 2", "1 != 2", "1 < 2", "1 <= 2", "1 > 2", "1 >= 2"])
def test_parse_comparison_operator(
    ast_matches_snapshot: Callable[[str], bool], source: str
) -> None:
    assert ast_matches_snapshot(source)


@pytest.mark.parametrize(
    "source",
    [
        "true and false",
        "true or false",
        "not true",
        "not (1 = 1)",
        "true or false and false",
        "1 < 2 and 3 > 4",
        "1 + 2 < 3 * 4",
    ],
)
def test_parse_boolean_expression(ast_matches_snapshot: Callable[[str], bool], source: str) -> None:
    assert ast_matches_snapshot(source)


# --- Filter ------------------------------------------------------------------


@pytest.mark.parametrize(
    "source",
    [
        "students[cohort >= 2024]",
        'students[cohort >= 2024][name = "Ada"]',
        "students[cohort >= 2024].name",
        "students[cohort >= 2024].{name}",
        "courses.lectures[week > 1]",
        "students[true] + 1",
    ],
)
def test_parse_filter(ast_matches_snapshot: Callable[[str], bool], source: str) -> None:
    assert ast_matches_snapshot(source)


# --- Errors ------------------------------------------------------------------


@pytest.mark.parametrize("source", PARSE_ERROR_QUERIES)
def test_parse_error(source: str, parse_error_matches_snapshot: ParseErrorChecker) -> None:
    assert parse_error_matches_snapshot(source)


# --- Field ref / projection --------------------------------------------------


@pytest.mark.parametrize(
    "source",
    [
        "ident",
        "{x: 1}.{x}",
        "{x: 1}.{x, y: x,}",
        "{x: 1}.{y: x + 1}",
        "{x: 1}.{*}",
        "(42).{x}",
        # Whitespace around the dot is insignificant.
        "students .{name}",
        "students. {name}",
        "students\n  .{name}",
    ],
)
def test_parse_field_ref_and_projection(
    ast_matches_snapshot: Callable[[str], bool], source: str
) -> None:
    assert ast_matches_snapshot(source)


# --- Group by ----------------------------------------------------------------


@pytest.mark.parametrize(
    "source",
    [
        "staff.group_by(title)",
        "staff.group_by(name, title)",
        "staff.group_by(*)",
        "staff.group_by(title, *)",
        "staff.group_by(title).{title, value}",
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
        "customers.{c: count(orders)}",
        "customers[count(orders) > 5]",
        "sum(sum(customers.orders.total))",
        "sum(orders.total) / count(orders)",
        "-sum(customers.age)",
        "not count(customers) > 0",
        "count (customers)",
        "count(customers.count)",
        "customers.{count: count(orders)}",
    ],
)
def test_parse_aggregate(ast_matches_snapshot: Callable[[str], bool], source: str) -> None:
    assert ast_matches_snapshot(source)


# --- Function names as ordinary names ----------------------------------------


@pytest.mark.parametrize(
    "source",
    [
        "count",
        "{count}",
        "{count: 1}.count",
        "{sum: 1, x: sum}",
        "t.{count}",
        "t.count[x > 1]",
        "t.group_by(count)",
        "{x: summary}",
        "{x: (1)}",
        "t.{y: (x)}",
    ],
)
def test_parse_function_name_as_name(
    ast_matches_snapshot: Callable[[str], bool], source: str
) -> None:
    assert ast_matches_snapshot(source)
