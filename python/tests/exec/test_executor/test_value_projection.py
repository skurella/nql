import pytest

from nql.catalog import SchemaCatalog
from tests.conftest import ExecutorChecker
from tests.queries import VALUE_PROJECTION_QUERIES


@pytest.mark.parametrize("source", VALUE_PROJECTION_QUERIES)
def test_value_projection_queries(
    source: str, catalog: SchemaCatalog, executor_matches_snapshot: ExecutorChecker
) -> None:
    assert executor_matches_snapshot(source, catalog)
