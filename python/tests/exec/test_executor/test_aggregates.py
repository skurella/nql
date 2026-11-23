import pytest

from nql.catalog import SchemaCatalog
from tests.conftest import ExecutorChecker
from tests.queries import AGGREGATE_QUERIES


@pytest.mark.parametrize("source", AGGREGATE_QUERIES)
def test_aggregate_queries(
    source: str, catalog: SchemaCatalog, executor_matches_snapshot: ExecutorChecker
) -> None:
    assert executor_matches_snapshot(source, catalog)
