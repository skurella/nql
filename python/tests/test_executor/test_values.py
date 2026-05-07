import pytest

from nql.catalog import SchemaCatalog
from tests.conftest import ExecutorChecker
from tests.queries import VALUE_CONSTRUCTION_QUERIES


@pytest.mark.parametrize("source", VALUE_CONSTRUCTION_QUERIES)
def test_value_construction_queries(
    source: str, catalog: SchemaCatalog, executor_matches_snapshot: ExecutorChecker
) -> None:
    assert executor_matches_snapshot(source, catalog)
