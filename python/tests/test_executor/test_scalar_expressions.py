import pytest

from nql.catalog import SchemaCatalog
from tests.conftest import ExecutorChecker
from tests.queries import SCALAR_EXPRESSION_QUERIES


@pytest.mark.parametrize("source", SCALAR_EXPRESSION_QUERIES)
def test_scalar_expression_queries(
    source: str, catalog: SchemaCatalog, executor_matches_snapshot: ExecutorChecker
) -> None:
    assert executor_matches_snapshot(source, catalog)
