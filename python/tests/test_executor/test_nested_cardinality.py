import pytest

from nql.catalog import SchemaCatalog
from tests.conftest import ExecutorChecker
from tests.queries import NESTED_CARDINALITY_QUERIES


@pytest.mark.parametrize("source", NESTED_CARDINALITY_QUERIES)
def test_nested_cardinality_queries(
    source: str, catalog: SchemaCatalog, executor_matches_snapshot: ExecutorChecker
) -> None:
    assert executor_matches_snapshot(source, catalog)
