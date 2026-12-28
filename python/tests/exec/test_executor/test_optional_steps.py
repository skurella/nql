"""What a step on an optional value gives where the value is null."""

import pytest

from nql.catalog import SchemaCatalog
from nql.errors import ExecutionError
from nql.exec.executor import Executor
from nql.planner import lqp
from nql.planner.lqp.builder import Builder
from nql.planner.parser import Parser
from nql.values import ErrorValue, Value
from tests.catalogs import build_optional_catalog
from tests.exec.test_executor.raw_executor import RawExecutor


def _run(source: str, catalog: SchemaCatalog) -> Value:
    return Executor(catalog).execute(Builder(catalog).build(Parser().parse(source)))


def _raw(source: str, catalog: SchemaCatalog) -> Value:
    return RawExecutor(catalog).raw_value(Builder(catalog).build(Parser().parse(source)))


# Each query with its result: a step on a null value gives null. `people` is Ada (age 36,
# scores [3, 4]), Bo (nothing) and Cy (age 20, scores []).
NULL_WHERE_THE_VALUE_IS_NULL: list[tuple[str, Value]] = [
    # A projection skips a null value, whatever its value holds there.
    ("people->(age.(it + 1))", [37, None, 21]),
    ("people->(age.{a: it})", [{"a": 36}, None, {"a": 20}]),
    ("people->[scores->(1)]", [[1, 1], None, []]),
    ("ys->(it + 1)", None),
    # A filter on a null list gives null.
    ("people->[scores[it > 3]]", [[4], None, []]),
    ("ys[it > 1]", None),
    # Group and flatten over a step on a null list.
    ("people->(count(group(scores->{v: it}, by: {v})))", [2, None, 0]),
    ("people->(count(flatten(scores->[xs])))", [6, None, 0]),
]


@pytest.mark.parametrize(("source", "expected"), NULL_WHERE_THE_VALUE_IS_NULL)
def test_a_null_value_gives_null(source: str, expected: Value) -> None:
    catalog = build_optional_catalog()
    assert _run(source, catalog) == expected


def test_a_body_gives_error_values_in_the_row_the_value_is_null() -> None:
    # The body reads the value as present, so in the null row it holds an
    # error value; the step drops it, and keeps the other rows' values.
    catalog = build_optional_catalog()
    step = Builder(catalog).build(Parser().parse("people->(age.(it + 1))"))
    assert isinstance(step, lqp.ProjectionNode)
    assert isinstance(step.value, lqp.ProjectionNode)
    executor = RawExecutor(catalog)
    assert executor.raw_value(step.value.value) == [
        37,
        ErrorValue("'int' is not optional, but found null"),
        21,
    ]
    assert executor.raw_value(step) == [37, None, 21]
    assert _raw("people->(age.(1 // 0))", catalog) == [
        ErrorValue("division by zero"),
        None,
        ErrorValue("division by zero"),
    ]


def test_an_error_in_a_present_row_stays() -> None:
    catalog = build_optional_catalog()
    with pytest.raises(ExecutionError, match="division by zero"):
        _run("people->(age.(1 // (it - 36)))", catalog)
