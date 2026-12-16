"""A call of a function whose variadic parameter takes arguments passed by
name: the implementation gets them by keyword, in the order the call writes
them; and a call without arguments is one value, the same in every row of
the context. Run through the functions of `tests/functions/variadic.py`."""

import pytest

from nql.catalog import SchemaCatalog
from nql.planner.lqp.builder import Builder
from nql.planner.parser import Parser
from nql.types.cardinality import Alignment, Axis, CatalogEntry
from nql.types.default_catalog import INT
from nql.types.type import NqlType, wrap
from nql.values import ErrorValue, Value
from tests.catalogs import build_casts_catalog
from tests.exec.test_executor.raw_executor import RawExecutor
from tests.functions.variadic import VARIADIC_FUNCTIONS


def _uneven_catalog() -> SchemaCatalog:
    """The casts catalog and `xs`, a list of lists of different lengths, an
    empty one included."""
    catalog = build_casts_catalog()
    rows = Axis(Alignment(CatalogEntry("xs")), optional=False)
    items = Axis(Alignment(CatalogEntry("xs.items")), optional=False)
    catalog.register("xs", wrap(NqlType(INT, optional=False), (rows, items)), [[1], [], [2, 3]])
    return catalog


def _run(parser: Parser, source: str) -> Value:
    catalog = _uneven_catalog()
    plan = Builder(catalog, functions=VARIADIC_FUNCTIONS).build(parser.parse(source))
    return RawExecutor(catalog).raw_value(plan)


@pytest.mark.parametrize(
    ("source", "expected"),
    [
        ("describe(a: 1)", "a=1"),
        ("describe(a: 1, b: 2)", "a=1,b=2"),
        ("describe(b: 1, a: 2)", "b=1,a=2"),
        ("describe(c: 3, a: 1, b: 2)", "c=3,a=1,b=2"),
        ("describe_after(5)", "5:"),
        ("describe_after(5, z: 1, y: 2)", "5:z=1,y=2"),
        ("describe_after(5, y: 2, z: 1)", "5:y=2,z=1"),
        ("describe(fields: 1)", "fields=1"),
    ],
)
def test_arguments_passed_by_name_reach_the_implementation_by_keyword_in_written_order(
    parser: Parser, source: str, expected: Value
) -> None:
    assert _run(parser, source) == expected


@pytest.mark.parametrize(
    ("source", "expected"),
    [
        ("rows.(describe(a: mark, b: 1))", ["a=7,b=1", "a=8,b=1"]),
        ("rows.(describe(b: 1, a: mark))", ["b=1,a=7", "b=1,a=8"]),
        ("describe(a: rows.mark, b: 3)", ["a=7,b=3", "a=8,b=3"]),
        ("xs.(it.(describe(a: it)))", [["a=1"], [], ["a=2", "a=3"]]),
        ("xs.(it.(describe(a: it, b: 0)))", [["a=1,b=0"], [], ["a=2,b=0", "a=3,b=0"]]),
    ],
)
def test_a_call_with_named_arguments_applies_per_element(
    parser: Parser, source: str, expected: Value
) -> None:
    assert _run(parser, source) == expected


def test_a_null_argument_gives_null(parser: Parser) -> None:
    assert _run(parser, "rows.(describe(a: bonus, b: mark))") == ["a=2,b=7", None]
    assert _run(parser, "rows.(describe(a: mark, b: bonus))") == ["a=7,b=2", None]


def test_an_error_argument_gives_that_error(parser: Parser) -> None:
    division = ErrorValue("division by zero")
    assert _run(parser, "rows.(describe(a: mark // 0, b: bonus))") == [division, division]
    assert _run(parser, "rows.(describe(a: bonus, b: mark // 0))") == [division, division]
    assert _run(parser, "rows.(describe(a: mark, b: mark // 0))") == [division, division]


_NO_ARGUMENTS: list[tuple[str, Value]] = [
    # At the top level, one value.
    ("describe()", ""),
    # In each row of a table, the same value.
    ("rows.(describe())", ["", ""]),
    ("rows[mark > 100].(describe())", []),
    ("rows.{n: describe()}", [{"n": ""}, {"n": ""}]),
    # At depth, in each row of lists of different lengths, an empty one included.
    ("xs.(it.(describe()))", [[""], [], ["", ""]]),
    ("xs.(describe())", ["", "", ""]),
    ("xs.{n: it.(describe())}", [{"n": [""]}, {"n": []}, {"n": ["", ""]}]),
    ("xs.(count(it.(describe())))", [1, 0, 2]),
]


@pytest.mark.parametrize(("source", "expected"), _NO_ARGUMENTS)
def test_a_call_without_arguments_is_the_same_value_in_every_row(
    parser: Parser, source: str, expected: Value
) -> None:
    assert _run(parser, source) == expected


def test_a_function_that_takes_null_elements_gets_them_as_null(parser: Parser) -> None:
    assert _run(parser, "rows.(takes(a: bonus))") == ["a=2!", "a=None!"]
    assert _run(parser, "rows.(takes(a: mark, b: bonus))") == ["a=7,b=2!", "a=8,b=None!"]


def test_an_error_of_a_function_without_arguments_is_an_error_value(parser: Parser) -> None:
    failed = ErrorValue("failed")
    assert _run(parser, "fail()") == failed
    assert _run(parser, "rows.(fail())") == [failed, failed]
    assert _run(parser, "xs.(it.(fail()))") == [[failed], [], [failed, failed]]
