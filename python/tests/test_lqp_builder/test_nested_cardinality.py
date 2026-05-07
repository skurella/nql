import pytest

from nql.catalog import SchemaCatalog
from tests.conftest import LqpChecker
from tests.queries import NESTED_CARDINALITY_QUERIES


@pytest.mark.parametrize("source", NESTED_CARDINALITY_QUERIES)
def test_nested_cardinality_queries(
    source: str, catalog: SchemaCatalog, lqp_matches_snapshot: LqpChecker
) -> None:
    assert lqp_matches_snapshot(source, catalog)
