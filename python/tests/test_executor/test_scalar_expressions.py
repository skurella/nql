import pytest

from nql.catalog import SchemaCatalog
from nql.exec.executor import Executor
from nql.planner.annotator import Annotator
from nql.planner.lqp_builder import Builder
from nql.planner.parser import Parser
from tests.conftest import ExecutorChecker
from tests.queries import SCALAR_EXPRESSION_QUERIES


@pytest.mark.parametrize("source", SCALAR_EXPRESSION_QUERIES)
def test_scalar_expression_queries(
    source: str, catalog: SchemaCatalog, executor_matches_snapshot: ExecutorChecker
) -> None:
    assert executor_matches_snapshot(source, catalog)


@pytest.mark.parametrize("source", ["7 % 0", "7.0 % 0", "7 % 0.0"])
def test_modulo_by_zero_raises(source: str, parser: Parser, catalog: SchemaCatalog) -> None:
    node = parser.parse(source)
    annotator = Annotator(catalog)
    annotator.annotate(node)
    plan = Builder(annotator).build(node)
    with pytest.raises(ZeroDivisionError):
        Executor(catalog).execute(plan)
