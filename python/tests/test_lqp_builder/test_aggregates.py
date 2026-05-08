import pytest

from nql.catalog import SchemaCatalog
from tests.conftest import LqpChecker
from tests.queries import AGGREGATE_QUERIES


@pytest.mark.parametrize("source", AGGREGATE_QUERIES)
def test_aggregate_queries(
    source: str, catalog: SchemaCatalog, lqp_matches_snapshot: LqpChecker
) -> None:
    assert lqp_matches_snapshot(source, catalog)
