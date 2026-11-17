import pytest

from nql.catalog import SchemaCatalog
from tests.conftest import LqpChecker
from tests.queries import FLATTEN_QUERIES


@pytest.mark.parametrize("source", FLATTEN_QUERIES)
def test_flatten_queries(
    source: str, catalog: SchemaCatalog, lqp_matches_snapshot: LqpChecker
) -> None:
    assert lqp_matches_snapshot(source, catalog)
