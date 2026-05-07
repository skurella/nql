import pytest

from nql.catalog import SchemaCatalog
from tests.conftest import ExecutorChecker
from tests.queries import SCOPE_QUERIES


@pytest.mark.parametrize("source", SCOPE_QUERIES)
def test_scope_queries(
    source: str, catalog: SchemaCatalog, executor_matches_snapshot: ExecutorChecker
) -> None:
    assert executor_matches_snapshot(source, catalog)
