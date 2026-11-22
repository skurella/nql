import pytest

from nql.catalog import SchemaCatalog
from tests.conftest import LqpChecker
from tests.queries import ACCESS_AND_PROJECTION_QUERIES


@pytest.mark.parametrize("source", ACCESS_AND_PROJECTION_QUERIES)
def test_access_and_projection_queries(
    source: str, catalog: SchemaCatalog, lqp_matches_snapshot: LqpChecker
) -> None:
    assert lqp_matches_snapshot(source, catalog)
