"""Results of queries with optional values (docs/types.md)."""

import pytest

from nql.catalog import SchemaCatalog
from nql.planner.lqp.builder import Builder
from nql.planner.parser import Parser
from tests.conftest import ExecutorChecker
from tests.queries import OPTIONAL_QUERIES
from tests.type_checked_executor import TypeCheckedExecutor, conforms


@pytest.mark.parametrize("source", OPTIONAL_QUERIES)
def test_optional_results(
    source: str, optional_catalog: SchemaCatalog, executor_matches_snapshot: ExecutorChecker
) -> None:
    assert executor_matches_snapshot(source, optional_catalog)


@pytest.mark.parametrize("source", OPTIONAL_QUERIES)
def test_every_value_has_its_nodes_type(source: str, optional_catalog: SchemaCatalog) -> None:
    plan = Builder(optional_catalog).build(Parser().parse(source))
    result = TypeCheckedExecutor(optional_catalog).execute(plan)
    assert conforms(result, plan.output_type) is None
