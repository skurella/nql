"""Results of queries with optional values (docs/types.md)."""

from typing import Any

import pytest

from nql.catalog import SchemaCatalog
from nql.errors import ExecutionError
from nql.exec.executor import Executor
from nql.planner.lqp.builder import Builder
from nql.planner.parser import Parser
from tests.conftest import ExecutorChecker
from tests.queries import OPTIONAL_EXECUTION_ERROR_QUERIES, OPTIONAL_QUERIES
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


@pytest.mark.parametrize("source", OPTIONAL_EXECUTION_ERROR_QUERIES)
def test_optional_execution_errors(
    source: str, optional_catalog: SchemaCatalog, snapshot: Any
) -> None:
    plan = Builder(optional_catalog).build(Parser().parse(source))
    with pytest.raises(ExecutionError) as exc_info:
        Executor(optional_catalog).execute(plan)
    assert str(exc_info.value) == snapshot
