import pytest

from nql.catalog import SchemaCatalog
from tests.conftest import LqpChecker
from tests.queries import SCOPE_QUERIES


@pytest.mark.parametrize("source", SCOPE_QUERIES)
def test_scope_queries(
    source: str, catalog: SchemaCatalog, lqp_matches_snapshot: LqpChecker
) -> None:
    assert lqp_matches_snapshot(source, catalog)
