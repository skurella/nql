import pytest

from nql.catalog import SchemaCatalog
from nql.exec.executor import Executor
from nql.planner.lqp.builder import Builder
from nql.planner.parser import Parser
from tests.conftest import ExecutorChecker
from tests.queries import AGGREGATE_QUERIES


@pytest.mark.parametrize("source", AGGREGATE_QUERIES)
def test_aggregate_queries(
    source: str, catalog: SchemaCatalog, executor_matches_snapshot: ExecutorChecker
) -> None:
    assert executor_matches_snapshot(source, catalog)


@pytest.mark.parametrize("op", ["min", "max", "avg"])
@pytest.mark.parametrize(
    "template",
    [
        "{op}(students[false].cohort)",
        # Nested empty: "MSc Communications" has no years, so no module credits.
        "degrees.{{x: {op}(flatten(years.modules.credits))}}",
    ],
)
def test_aggregate_on_empty_is_null(
    op: str, template: str, parser: Parser, catalog: SchemaCatalog
) -> None:
    node = parser.parse(template.format(op=op))
    plan = Builder(catalog).build(node)
    result = Executor(catalog).execute(plan)
    assert result is None or None in [row["x"] for row in result]  # type: ignore[index, union-attr]


def test_sum_of_empty_float_input_is_float_zero(parser: Parser, catalog: SchemaCatalog) -> None:
    node = parser.parse("sum(students[false].(cohort / 2))")
    result = Executor(catalog).execute(Builder(catalog).build(node))
    assert result == 0.0 and type(result) is float
