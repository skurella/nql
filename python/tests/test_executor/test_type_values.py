import pytest

from nql.catalog import SchemaCatalog
from tests.conftest import ExecutorChecker
from tests.queries import TYPE_VALUE_QUERIES


@pytest.mark.parametrize("source", TYPE_VALUE_QUERIES)
def test_type_value_queries(
    source: str, catalog: SchemaCatalog, executor_matches_snapshot: ExecutorChecker
) -> None:
    assert executor_matches_snapshot(source, catalog)
