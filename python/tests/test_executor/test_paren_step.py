import pytest

from nql.catalog import SchemaCatalog
from tests.conftest import ExecutorChecker
from tests.queries import PAREN_STEP_QUERIES


@pytest.mark.parametrize("source", PAREN_STEP_QUERIES)
def test_paren_step_queries(
    source: str, catalog: SchemaCatalog, executor_matches_snapshot: ExecutorChecker
) -> None:
    assert executor_matches_snapshot(source, catalog)
