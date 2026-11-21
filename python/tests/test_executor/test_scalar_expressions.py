import pytest

from nql.catalog import SchemaCatalog
from nql.errors import ExecutionError
from nql.exec.executor import Executor
from nql.planner.lqp.builder import Builder
from nql.planner.parser import Parser
from tests.conftest import ExecutorChecker
from tests.queries import SCALAR_EXPRESSION_QUERIES


@pytest.mark.parametrize("source", SCALAR_EXPRESSION_QUERIES)
def test_scalar_expression_queries(
    source: str, catalog: SchemaCatalog, executor_matches_snapshot: ExecutorChecker
) -> None:
    assert executor_matches_snapshot(source, catalog)


@pytest.mark.parametrize(
    ("source", "message"),
    [
        ("7 / 0", "division by zero"),
        ("7.0 / 0", "division by zero"),
        ("7 / 0.0", "division by zero"),
        ("7 % 0", "modulo by zero"),
        ("7.0 % 0", "modulo by zero"),
        ("7 % 0.0", "modulo by zero"),
        ("7 / -0.0", "division by zero"),
        ("students.(cohort / 0)", "division by zero"),
        ("students.(cohort % 0)", "modulo by zero"),
        ("courses.{x: lectures.(week / 0)}", "division by zero"),
        ("7 // 0", "division by zero"),
        (f"{10**400} / 3", "too large for a float"),
        ("students.(cohort // 0)", "division by zero"),
        ("courses.{x: lectures.(week // 0)}", "division by zero"),
    ],
)
def test_by_zero_raises(source: str, message: str, parser: Parser, catalog: SchemaCatalog) -> None:
    node = parser.parse(source)
    plan = Builder(catalog).build(node)
    with pytest.raises(ExecutionError, match=message):
        Executor(catalog).execute(plan)
